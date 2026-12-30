//! The native voice lifecycle through Client, without touching real audio hardware.
#![allow(clippy::unwrap_used, reason = "integration tests fail loudly")]
use sovra_core::{
    AgentConfig, Command, Event,
    voice::{AudioControl, AudioDevice, AudioError, VoiceCommand, VoiceEvent, VoiceState},
};
use sovra_runtime::{Client, RuntimeServices, VoiceConfig};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc::{Receiver, RecvTimeoutError},
    },
    time::Duration,
};

#[derive(Default)]
struct Audio {
    recordings: AtomicUsize,
    playbacks: AtomicUsize,
    active: AtomicUsize,
}
impl AudioDevice for Audio {
    fn record(
        &self,
        directory: &Path,
        controls: &Receiver<AudioControl>,
        ready: Box<dyn Fn(sovra_core::voice::AudioInputStatus) + Send>,
    ) -> Result<Vec<PathBuf>, AudioError> {
        self.recordings.fetch_add(1, Ordering::SeqCst);
        self.active.fetch_add(1, Ordering::SeqCst);
        ready(sovra_core::voice::AudioInputStatus::Ready {
            device: "Test microphone".into(),
        });
        ready(sovra_core::voice::AudioInputStatus::Level(42));
        let path = directory.join("recording-0.wav");
        let result = match controls.recv_timeout(Duration::from_secs(5)) {
            Ok(AudioControl::Finish) => std::fs::write(&path, b"test audio")
                .map(|()| vec![path])
                .map_err(|e| AudioError::Device(e.to_string())),
            Ok(AudioControl::Cancel) | Err(RecvTimeoutError::Disconnected) => Ok(Vec::new()),
            _ => Err(AudioError::Device("test microphone timed out".into())),
        };
        self.active.fetch_sub(1, Ordering::SeqCst);
        result
    }
    fn record_project(
        &self,
        path: &Path,
        source: sovra_core::projects::RecordingSource,
        controls: &Receiver<AudioControl>,
        ready: Box<dyn Fn(sovra_core::voice::AudioInputStatus) + Send>,
    ) -> Result<(), AudioError> {
        assert_eq!(source, sovra_core::projects::RecordingSource::Microphone);
        for take in self.record(path.parent().unwrap(), controls, ready)? {
            std::fs::rename(take, path).unwrap();
        }
        Ok(())
    }

    fn play(
        &self,
        _: &Path,
        controls: &Receiver<AudioControl>,
        ready: Box<dyn FnOnce() + Send>,
    ) -> Result<(), AudioError> {
        self.playbacks.fetch_add(1, Ordering::SeqCst);
        self.active.fetch_add(1, Ordering::SeqCst);
        ready();
        loop {
            match controls.recv_timeout(Duration::from_secs(5)) {
                Ok(AudioControl::Pause | AudioControl::Resume) => {}
                Ok(AudioControl::Cancel | AudioControl::Finish)
                | Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => panic!("playback must be stopped"),
            }
        }
        self.active.fetch_sub(1, Ordering::SeqCst);
        Ok(())
    }
}
fn start(path: &Path, audio: Arc<dyn AudioDevice>) -> Client {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    sovra_runtime::start_with_services(
        "test",
        AgentConfig::default(),
        RuntimeServices {
            voice: Some(VoiceConfig {
                directory: path.to_owned(),
                audio,
            }),
            ..RuntimeServices::default()
        },
    )
    .unwrap()
}
fn send(client: &Client, command: VoiceCommand) {
    client.send(Command::Voice(command)).unwrap();
}
fn stage(name: &'static str) {
    *STAGE.lock().unwrap() = name;
}

static STAGE: std::sync::Mutex<&'static str> = std::sync::Mutex::new("none");

async fn next(client: &Client) -> VoiceEvent {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Event::Voice(event) = client.events().recv().await.unwrap() {
                return event;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("no voice event at stage {}", *STAGE.lock().unwrap()))
}
async fn state(client: &Client, predicate: impl Fn(&VoiceState) -> bool) -> VoiceState {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let VoiceEvent::Changed(state) = next(client).await
                && predicate(&state)
            {
                return state;
            }
        }
    })
    .await
    .unwrap()
}
async fn shutdown(client: &Client) {
    client.send(Command::Shutdown).unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        while !matches!(client.events().recv().await.unwrap(), Event::Stopped) {}
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn closing_the_window_finishes_a_project_recording_before_background_work() {
    use sovra_core::{
        projects::{
            ProjectCommand, ProjectEvent, RecordingCommand, RecordingPhase, RecordingSource,
        },
        residency::{PresenceCommand, WindowState},
    };

    let root = tempfile::tempdir().unwrap();
    let audio = Arc::new(Audio::default());
    let client = sovra_runtime::start_with_services(
        "window-close",
        AgentConfig::default(),
        RuntimeServices {
            voice: Some(VoiceConfig {
                directory: root.path().join("voice"),
                audio: audio.clone(),
            }),
            projects: Some(root.path().join("projects")),
            ..RuntimeServices::default()
        },
    )
    .unwrap();
    client
        .send(Command::Projects(ProjectCommand::Create {
            id: "kitchen".into(),
            name: "Kitchen refit".into(),
            chat: None,
        }))
        .unwrap();
    client
        .send(Command::Projects(ProjectCommand::Recording(
            RecordingCommand::Start {
                id: "kitchen".into(),
                source: RecordingSource::Microphone,
            },
        )))
        .unwrap();
    let name = tokio::time::timeout(Duration::from_secs(10), async {
        let mut closed = false;
        loop {
            if let Event::Projects(ProjectEvent::Recording(status)) =
                client.events().recv().await.unwrap()
            {
                match status.phase {
                    RecordingPhase::Running(_) if !closed => {
                        closed = true;
                        assert_eq!(audio.active.load(Ordering::SeqCst), 1);
                        client
                            .send(Command::Presence(PresenceCommand::Window(
                                WindowState::Closed,
                            )))
                            .unwrap();
                    }
                    RecordingPhase::Starting
                    | RecordingPhase::Running(_)
                    | RecordingPhase::Saving => {}
                    RecordingPhase::Saved(name) if closed => break name,
                    other => panic!("closing the window should save the recording, got {other:?}"),
                }
            }
        }
    })
    .await
    .expect("recording ends without shutting down the runtime");
    assert_eq!(audio.active.load(Ordering::SeqCst), 0);
    let folder = root.path().join("recordings/project-kitchen");
    assert_eq!(std::fs::read(folder.join(&name)).unwrap(), b"test audio");
    assert_eq!(folder.read_dir().unwrap().count(), 1);
    // Stopping through the window lifecycle publishes the same catalogue
    // entry as the Stop button, even without a second request from the UI.
    let items = saved_recordings(&client).await;
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].project_id, "kitchen");
    assert_eq!(items[0].name, name);
    assert_eq!(items[0].source, RecordingSource::Microphone);
    assert_eq!(items[0].bytes, 10);
    shutdown(&client).await;
}

async fn saved_recordings(client: &Client) -> Vec<sovra_core::projects::SavedRecording> {
    recordings_once(client, |_| true).await
}

/// The recordings once the list of them is as `wanted`. Deleting a project, and bringing one
/// back, reads the list by itself. So there can be one more on its way from before the last
/// change, and which of them comes first is nobody's to say.
async fn recordings_once(
    client: &Client,
    wanted: impl Fn(&[sovra_core::projects::SavedRecording]) -> bool,
) -> Vec<sovra_core::projects::SavedRecording> {
    use sovra_core::projects::ProjectEvent;
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Event::Projects(ProjectEvent::Recordings { items, notice }) =
                client.events().recv().await.unwrap()
            {
                assert_eq!(notice, None);
                if wanted(&items) {
                    return items;
                }
            }
        }
    })
    .await
    .expect("recording catalogue")
}

#[tokio::test]
async fn recording_catalogue_reopens_refreshes_and_rejects_unknown_files() {
    use sovra_core::projects::{ProjectCommand, ProjectEvent, RecordingCommand, RecordingSource};
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("recordings/project-kitchen");
    // Match the recorder's private directories even under a shared umask.
    let mut dirs = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut dirs, 0o700);
    dirs.recursive(true).create(&folder).unwrap();
    let name = "2026-12-23T11-12-09.018 UTC - Screen.mkv";
    std::fs::write(folder.join(name), b"test video").unwrap();
    let client = sovra_runtime::start_with_services(
        "recordings",
        AgentConfig::default(),
        RuntimeServices {
            projects: Some(root.path().join("projects")),
            ..RuntimeServices::default()
        },
    )
    .unwrap();
    let project = |command| client.send(Command::Projects(command)).unwrap();
    project(ProjectCommand::Create {
        id: "kitchen".into(),
        name: "Kitchen refit".into(),
        chat: None,
    });
    project(ProjectCommand::Load);
    let items = saved_recordings(&client).await;
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].source, RecordingSource::Screen);
    assert_eq!(items[0].name, name);
    let refresh = || project(ProjectCommand::Recording(RecordingCommand::Refresh));
    project(ProjectCommand::Delete {
        id: "kitchen".into(),
    });
    refresh();
    recordings_once(&client, <[_]>::is_empty).await;
    project(ProjectCommand::Restore {
        id: "kitchen".into(),
    });
    let back = recordings_once(&client, |items| !items.is_empty()).await;
    assert_eq!(back, items);
    project(ProjectCommand::Recording(RecordingCommand::Open {
        id: "kitchen".into(),
        name: "../other-file.mkv".into(),
    }));
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Event::Projects(ProjectEvent::RecordingProblem(message)) =
                client.events().recv().await.unwrap()
            {
                assert!(message.contains("Refresh"));
                break;
            }
        }
    })
    .await
    .expect("invalid path refused");
    std::fs::remove_file(folder.join(name)).unwrap();
    refresh();
    recordings_once(&client, <[_]>::is_empty).await;
    shutdown(&client).await;
}

#[tokio::test]
async fn voice_startup_follows_ready_and_unconfigured_refresh_is_explicit() {
    let root = tempfile::tempdir().unwrap();
    let client = start(root.path(), Arc::new(Audio::default()));
    let first = tokio::time::timeout(Duration::from_secs(10), client.events().recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        first,
        Event::Ready {
            version: "test".into()
        }
    );
    state(&client, |voice| !voice.installed).await;
    shutdown(&client).await;

    let client = sovra_runtime::start("unconfigured").unwrap();
    let events = client.events();
    let first = tokio::time::timeout(Duration::from_secs(10), events.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        first,
        Event::Ready {
            version: "unconfigured".into()
        }
    );
    client.send(Command::Ping).unwrap();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(10), events.recv())
            .await
            .unwrap()
            .unwrap(),
        Event::Pong
    );
    send(&client, VoiceCommand::Refresh);
    state(&client, |voice| !voice.supported && !voice.installed).await;
    shutdown(&client).await;
}

#[tokio::test]
async fn missing_voice_never_opens_audio_and_settings_survive_restart() {
    let root = tempfile::tempdir().unwrap();
    let audio = Arc::new(Audio::default());
    let client = start(root.path(), audio.clone());
    state(&client, |s| !s.installed).await;
    send(
        &client,
        VoiceCommand::Record {
            session_id: "draft".into(),
            request_id: 7,
        },
    );
    state(&client, |s| s.notice.is_some()).await;
    assert_eq!(audio.recordings.load(Ordering::SeqCst), 0);
    send(&client, VoiceCommand::SetEnabled(false));
    state(&client, |s| !s.enabled).await;
    send(&client, VoiceCommand::SetSpeed(125));
    state(&client, |s| s.speed_percent == 125).await;
    shutdown(&client).await;
    let client = start(root.path(), audio.clone());
    state(&client, |s| !s.enabled && s.speed_percent == 125).await;
    shutdown(&client).await;
    assert_eq!(audio.active.load(Ordering::SeqCst), 0);
}

#[cfg(any(
    all(
        target_os = "macos",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ),
    all(target_os = "linux", target_arch = "x86_64")
))]
fn fixture(root: &Path) {
    use std::os::unix::fs::PermissionsExt as _;
    let platform = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "osx-arm64",
        ("macos", "x86_64") => "osx-x64",
        ("linux", "x86_64") => "linux-x64",
        _ => return,
    };
    let engine = format!("sherpa-onnx-v2.0.3-{platform}-shared");
    let installed = root.join("installed");
    let mut inventory = Vec::new();
    let files = [
        (
            format!("{engine}/bin/sherpa-onnx-offline"),
            "#!/bin/sh\nprintf '%s' '{\"text\":\"Buy milk.\",\"lang\":\"en\"}'\n",
        ),
        (
            format!("{engine}/bin/sherpa-onnx-offline-tts"),
            "#!/bin/sh\nexit 0\n",
        ),
        (
            "sherpa-onnx-whisper-base/base-encoder.int8.onnx".into(),
            "fixture",
        ),
        (
            "sherpa-onnx-whisper-base/base-decoder.int8.onnx".into(),
            "fixture",
        ),
        ("sherpa-onnx-whisper-base/base-tokens.txt".into(), "fixture"),
        (
            "kokoro-int8-multi-lang-v1_0/model.int8.onnx".into(),
            "fixture",
        ),
        ("kokoro-int8-multi-lang-v1_0/voices.bin".into(), "fixture"),
        ("kokoro-int8-multi-lang-v1_0/tokens.txt".into(), "fixture"),
        (
            "kokoro-int8-multi-lang-v1_0/lexicon-us-en.txt".into(),
            "fixture",
        ),
    ];
    for (name, contents) in files {
        let path = installed.join(&name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, contents).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
        inventory.push((name, contents.len()));
    }
    std::fs::write(
        installed.join("inventory.json"),
        serde_json::to_vec(&inventory).unwrap(),
    )
    .unwrap();
    std::fs::write(
        installed.join("sovra-revision.txt"),
        "sherpa-2.0.3-whisper-base-kokoro-1.0-int8-v1",
    )
    .unwrap();
}

#[cfg(any(
    all(
        target_os = "macos",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ),
    all(target_os = "linux", target_arch = "x86_64")
))]
#[tokio::test]
async fn dictation_is_session_scoped_cancel_discards_and_disable_stops_playback() {
    use sovra_core::voice::VoiceActivity;
    let root = tempfile::tempdir().unwrap();
    fixture(root.path());
    let audio = Arc::new(Audio::default());
    let client = start(root.path(), audio.clone());
    state(&client, VoiceState::ready).await;
    assert_eq!(audio.recordings.load(Ordering::SeqCst), 0);
    send(
        &client,
        VoiceCommand::Record {
            session_id: "original-chat".into(),
            request_id: 7,
        },
    );
    let recording = state(&client, |s| {
        s.activity == VoiceActivity::Recording && s.input_level == 42
    })
    .await;
    assert_eq!(recording.microphone.as_deref(), Some("Test microphone"));
    send(&client, VoiceCommand::FinishRecording);
    loop {
        if let VoiceEvent::Transcript {
            session_id,
            request_id,
            text,
        } = next(&client).await
        {
            assert_eq!(
                (session_id, request_id, text),
                ("original-chat".into(), 7, "Buy milk.".into())
            );
            break;
        }
    }
    let completed = state(&client, |s| s.activity == VoiceActivity::Idle).await;
    assert_eq!(completed.detected_languages, ["en"]);
    send(
        &client,
        VoiceCommand::Record {
            session_id: "cancelled".into(),
            request_id: 8,
        },
    );
    state(&client, |s| s.activity == VoiceActivity::Recording).await;
    send(&client, VoiceCommand::Cancel);
    loop {
        match next(&client).await {
            VoiceEvent::Transcript { .. } => panic!("cancelled words must not reach the draft"),
            VoiceEvent::Changed(s) if s.activity == VoiceActivity::Idle => break,
            VoiceEvent::Changed(_) => {}
            VoiceEvent::RecordingRejected { notice, .. } => {
                panic!("unexpected recording rejection: {notice}")
            }
        }
    }
    assert_eq!(audio.active.load(Ordering::SeqCst), 0);
    send(
        &client,
        VoiceCommand::Speak {
            message_id: "reply".into(),
            text: "Hello.".into(),
        },
    );
    state(&client, |s| s.activity == VoiceActivity::Speaking).await;
    send(&client, VoiceCommand::Pause);
    state(&client, |s| s.activity == VoiceActivity::Paused).await;
    send(&client, VoiceCommand::Resume);
    state(&client, |s| s.activity == VoiceActivity::Speaking).await;
    send(&client, VoiceCommand::SetEnabled(false));
    state(&client, |s| !s.enabled).await;
    assert_eq!(audio.active.load(Ordering::SeqCst), 0);
    assert_eq!(audio.playbacks.load(Ordering::SeqCst), 1);
    send(&client, VoiceCommand::Remove);
    state(&client, |s| !s.installed).await;
    assert!(!root.path().join("installed").exists());
    shutdown(&client).await;
}

#[cfg(any(
    all(
        target_os = "macos",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ),
    all(target_os = "linux", target_arch = "x86_64")
))]
#[tokio::test]
async fn transcription_retry_reuses_audio_and_keeps_the_request_identity() {
    use sovra_core::voice::VoiceActivity;
    let root = tempfile::tempdir().unwrap();
    fixture(root.path());
    let engine = std::fs::read_dir(root.path().join("installed"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("sherpa-onnx-v2.0.3-")
        })
        .unwrap()
        .join("bin/sherpa-onnx-offline");
    let working = std::fs::read(&engine).unwrap();
    let audio = Arc::new(Audio::default());
    let client = start(root.path(), audio.clone());
    state(&client, VoiceState::ready).await;
    // Fail inference after capture, without touching the audio adapter.
    std::fs::write(&engine, "#!/bin/sh\nexit 1\n").unwrap();
    send(
        &client,
        VoiceCommand::Record {
            session_id: "kept-chat".into(),
            request_id: 19,
        },
    );
    state(&client, |s| s.activity == VoiceActivity::Recording).await;
    send(&client, VoiceCommand::FinishRecording);
    state(&client, |s| s.can_retry).await;
    assert_eq!(audio.recordings.load(Ordering::SeqCst), 1);
    assert!(std::fs::read_dir(root.path()).unwrap().any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with("audio-")
    }));
    std::fs::write(&engine, working).unwrap();
    send(&client, VoiceCommand::RetryTranscription);
    loop {
        if let VoiceEvent::Transcript {
            session_id,
            request_id,
            text,
        } = next(&client).await
        {
            assert_eq!(
                (session_id, request_id, text),
                ("kept-chat".into(), 19, "Buy milk.".into())
            );
            break;
        }
    }
    state(&client, |s| {
        s.activity == VoiceActivity::Idle && !s.can_retry
    })
    .await;
    assert_eq!(
        audio.recordings.load(Ordering::SeqCst),
        1,
        "Retry must not reopen the microphone"
    );
    assert!(!std::fs::read_dir(root.path()).unwrap().any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with("audio-")
    }));
    shutdown(&client).await;
}

#[tokio::test]
async fn another_copy_cannot_remove_an_active_voice_installation() {
    let root = tempfile::tempdir().unwrap();
    let first = start(root.path(), Arc::new(Audio::default()));
    state(&first, |s| !s.installed).await;
    let sentinel = root.path().join("downloads");
    std::fs::create_dir(&sentinel).unwrap();
    std::fs::write(sentinel.join("keep.txt"), "owned by the first process").unwrap();
    let second = start(root.path(), Arc::new(Audio::default()));
    state(&second, |s| !s.supported && s.notice.is_some()).await;
    send(&second, VoiceCommand::Remove);
    state(&second, |s| !s.supported).await;
    assert!(sentinel.join("keep.txt").exists());
    shutdown(&second).await;
    shutdown(&first).await;
}

#[cfg(any(
    all(
        target_os = "macos",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ),
    all(target_os = "linux", target_arch = "x86_64")
))]
#[tokio::test]
async fn permission_denial_is_recoverable_without_claiming_to_record() {
    use sovra_core::voice::VoiceActivity;
    struct Denied;
    impl AudioDevice for Denied {
        fn record(
            &self,
            _: &Path,
            _: &Receiver<AudioControl>,
            status: Box<dyn Fn(sovra_core::voice::AudioInputStatus) + Send>,
        ) -> Result<Vec<PathBuf>, AudioError> {
            status(sovra_core::voice::AudioInputStatus::PermissionRequested);
            Err(AudioError::Permission(
                sovra_core::voice::MicrophoneIssue::Denied,
            ))
        }
        fn play(
            &self,
            _: &Path,
            _: &Receiver<AudioControl>,
            _: Box<dyn FnOnce() + Send>,
        ) -> Result<(), AudioError> {
            panic!("not playback")
        }
    }
    let root = tempfile::tempdir().unwrap();
    fixture(root.path());
    let client = start(root.path(), Arc::new(Denied));
    state(&client, VoiceState::ready).await;
    send(
        &client,
        VoiceCommand::Record {
            session_id: "draft".into(),
            request_id: 1,
        },
    );
    loop {
        match next(&client).await {
            VoiceEvent::Changed(state) => {
                assert_ne!(state.activity, VoiceActivity::Recording);
                assert_ne!(state.activity, VoiceActivity::Transcribing);
                if state.microphone_issue.is_some() {
                    assert_eq!(state.activity, VoiceActivity::Idle);
                    assert!(!state.can_retry);
                    assert!(state.notice.unwrap().contains("Microphone access is off"));
                    break;
                }
            }
            VoiceEvent::Transcript { .. } => panic!("denial cannot produce a transcript"),
            VoiceEvent::RecordingRejected { .. } => panic!("installed fixture accepts the request"),
        }
    }
    shutdown(&client).await;
}

#[cfg(any(
    all(
        target_os = "macos",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ),
    all(target_os = "linux", target_arch = "x86_64")
))]
#[tokio::test]
async fn read_aloud_starts_after_the_leading_span_and_reuses_one_process() {
    use sovra_core::voice::{VoiceActivity, speech_chunks};
    let root = tempfile::tempdir().unwrap();
    fixture(root.path());
    let log = install_session_speaker(root.path());
    let audio = Arc::new(HeldAudio::default());
    let client = start(root.path(), audio.clone());
    state(&client, VoiceState::ready).await;
    let passage = "Dinner is at seven. Please bring the salad. We will eat outside.";
    let chunks = speech_chunks(passage);
    assert!(chunks.len() > 1);
    assert!(chunks[0].chars().count() <= 160);
    assert_eq!(chunks[0], "Dinner is at seven.");
    send(
        &client,
        VoiceCommand::Speak {
            message_id: "dinner".into(),
            text: passage.into(),
        },
    );
    let speaking = state(&client, |s| s.activity == VoiceActivity::Speaking).await;
    assert_eq!(speaking.message_id.as_deref(), Some("dinner"));
    assert!(audio.playbacks.load(Ordering::SeqCst) >= 1);
    let started = speech_log(&log);
    assert_eq!(
        started.len(),
        1,
        "later spans must wait until playback has started"
    );
    assert_eq!(started[0]["text"].as_str(), Some("Dinner is at seven."));
    assert!(started[0]["text"].as_str().unwrap().chars().count() <= 160);
    assert!(!started[0]["text"].as_str().unwrap().contains("salad"));
    assert_eq!(started[0]["speed"].as_u64(), Some(100));
    let pid = pid_of(&started[0]);
    let mut reap = Reap(pid);
    assert!(process_alive(pid));
    // Speed chosen during this reading applies to the next one only.
    send(&client, VoiceCommand::SetSpeed(150));
    state(&client, |s| s.speed_percent == 150).await;
    audio.release.store(true, Ordering::SeqCst);
    let finished = wait_lines(&log, chunks.len()).await;
    assert_eq!(finished.len(), chunks.len());
    for (line, chunk) in finished.iter().zip(chunks.iter()) {
        assert_eq!(line["text"].as_str(), Some(*chunk));
        assert_eq!(line["speed"].as_u64(), Some(100));
        assert_eq!(pid_of(line), pid);
    }
    state(&client, |s| s.activity == VoiceActivity::Idle).await;
    audio.release.store(false, Ordering::SeqCst);
    let second = "Lunch is at noon. Bring bread.";
    let second_chunks = speech_chunks(second);
    send(
        &client,
        VoiceCommand::Speak {
            message_id: "lunch".into(),
            text: second.into(),
        },
    );
    state(&client, |s| {
        s.activity == VoiceActivity::Speaking && s.message_id.as_deref() == Some("lunch")
    })
    .await;
    let expected_lines = chunks.len() + second_chunks.len();
    let both = wait_lines(&log, expected_lines).await;
    assert_eq!(both.len(), expected_lines);
    assert_eq!(both[chunks.len()]["text"].as_str(), Some(second_chunks[0]));
    assert_eq!(
        both.last().unwrap()["text"].as_str(),
        second_chunks.last().copied()
    );
    for line in &both[chunks.len()..] {
        assert_eq!(line["speed"].as_u64(), Some(150));
        assert_eq!(pid_of(line), pid);
    }
    assert!(process_alive(pid));
    send(&client, VoiceCommand::Stop);
    state(&client, |s| s.activity == VoiceActivity::Idle).await;
    assert_eq!(audio.active.load(Ordering::SeqCst), 0);
    assert!(
        process_alive(pid),
        "stop ends playback and keeps the speaker"
    );
    send(&client, VoiceCommand::Remove);
    state(&client, |s| !s.installed).await;
    wait_until_gone(pid).await;
    shutdown(&client).await;
    assert!(!process_alive(pid));
    reap.0 = 0;
}

#[cfg(any(
    all(
        target_os = "macos",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ),
    all(target_os = "linux", target_arch = "x86_64")
))]
#[tokio::test]
async fn read_aloud_refuses_empty_long_unready_and_recording_and_keeps_speed() {
    use sovra_core::voice::VoiceActivity;
    let root = tempfile::tempdir().unwrap();
    let audio = Arc::new(Audio::default());
    let client = start(root.path(), audio.clone());
    stage("missing-installed");
    state(&client, |s| !s.installed).await;
    send(
        &client,
        VoiceCommand::Speak {
            message_id: "missing".into(),
            text: "Hello.".into(),
        },
    );
    stage("missing-notice");
    let refused = state(&client, |s| s.notice.is_some()).await;
    assert_eq!(
        refused.notice.as_deref(),
        Some("Add Voice to use your microphone or listen to messages.")
    );
    assert_eq!(audio.playbacks.load(Ordering::SeqCst), 0);
    shutdown(&client).await;

    let root = tempfile::tempdir().unwrap();
    fixture(root.path());
    let audio = Arc::new(Audio::default());
    let client = start(root.path(), audio.clone());
    stage("disabled-ready");
    state(&client, VoiceState::ready).await;
    send(&client, VoiceCommand::SetEnabled(false));
    stage("disabled-off");
    state(&client, |s| !s.enabled).await;
    send(
        &client,
        VoiceCommand::Speak {
            message_id: "off".into(),
            text: "Hello.".into(),
        },
    );
    stage("disabled-notice");
    let refused = state(&client, |s| s.notice.is_some()).await;
    assert_eq!(
        refused.notice.as_deref(),
        Some("Turn on Voice in Plugins to use it.")
    );
    assert_eq!(audio.playbacks.load(Ordering::SeqCst), 0);
    shutdown(&client).await;

    let root = tempfile::tempdir().unwrap();
    fixture(root.path());
    let audio = Arc::new(Audio::default());
    let client = start(root.path(), audio.clone());
    stage("blank-ready");
    state(&client, VoiceState::ready).await;
    send(
        &client,
        VoiceCommand::Speak {
            message_id: "blank".into(),
            text: "   ".into(),
        },
    );
    stage("blank-notice");
    let refused = state(&client, |s| s.notice.is_some()).await;
    assert_eq!(
        refused.notice.as_deref(),
        Some("There are no words to read in this message.")
    );
    send(
        &client,
        VoiceCommand::Speak {
            message_id: "huge".into(),
            text: "a".repeat(100_001),
        },
    );
    stage("too-long");
    let refused = state(&client, |s| {
        s.notice
            .as_deref()
            .is_some_and(|notice| notice.contains("too long"))
    })
    .await;
    assert_eq!(
        refused.notice.as_deref(),
        Some(
            "This message is too long to read at once. Choose Listen to a message in Skills and paste a shorter passage."
        )
    );
    assert_eq!(audio.playbacks.load(Ordering::SeqCst), 0);
    send(
        &client,
        VoiceCommand::Record {
            session_id: "draft".into(),
            request_id: 3,
        },
    );
    stage("recording");
    state(&client, |s| s.activity == VoiceActivity::Recording).await;
    send(
        &client,
        VoiceCommand::Speak {
            message_id: "during".into(),
            text: "Hello.".into(),
        },
    );
    stage("recording-notice");
    let refused = state(&client, |s| {
        s.notice
            .as_deref()
            .is_some_and(|notice| notice.contains("Finish or cancel"))
    })
    .await;
    assert_eq!(
        refused.notice.as_deref(),
        Some("Finish or cancel your recording before listening to a message.")
    );
    assert_eq!(audio.playbacks.load(Ordering::SeqCst), 0);
    send(&client, VoiceCommand::Cancel);
    stage("recording-cancelled");
    state(&client, |s| s.activity == VoiceActivity::Idle).await;

    let engine = asr_executable(root.path());
    let working = std::fs::read(&engine).unwrap();
    std::fs::write(&engine, "#!/bin/sh\nexit 1\n").unwrap();
    send(
        &client,
        VoiceCommand::Record {
            session_id: "kept".into(),
            request_id: 4,
        },
    );
    stage("retry-recording");
    state(&client, |s| s.activity == VoiceActivity::Recording).await;
    send(&client, VoiceCommand::FinishRecording);
    stage("retry-kept");
    state(&client, |s| s.can_retry).await;
    send(
        &client,
        VoiceCommand::Speak {
            message_id: "kept-words".into(),
            text: "Hello.".into(),
        },
    );
    stage("retry-notice");
    let refused = state(&client, |s| {
        s.notice
            .as_deref()
            .is_some_and(|notice| notice.contains("Retry or discard"))
    })
    .await;
    assert_eq!(
        refused.notice.as_deref(),
        Some("Retry or discard your kept recording before listening to a message.")
    );
    assert_eq!(audio.playbacks.load(Ordering::SeqCst), 0);
    std::fs::write(&engine, working).unwrap();
    send(&client, VoiceCommand::SetSpeed(150));
    stage("speed-saved");
    state(&client, |s| s.speed_percent == 150).await;
    shutdown(&client).await;

    let log = install_session_speaker(root.path());
    // Hold playback open until Speaking is visible, as the leading-span test does.
    // Releasing from the start finishes the job before that event is observed.
    let audio = Arc::new(HeldAudio::default());
    let client = start(root.path(), audio.clone());
    stage("speed-restored");
    let restored = state(&client, |s| s.installed && s.speed_percent == 150).await;
    assert_eq!(restored.speed_percent, 150);
    send(
        &client,
        VoiceCommand::Speak {
            message_id: "paced".into(),
            text: "Hello.".into(),
        },
    );
    stage("paced-speaking");
    state(&client, |s| s.activity == VoiceActivity::Speaking).await;
    let spoken = wait_lines(&log, 1).await;
    assert_eq!(spoken[0]["text"].as_str(), Some("Hello."));
    assert_eq!(spoken[0]["speed"].as_u64(), Some(150));
    let pid = pid_of(&spoken[0]);
    let mut reap = Reap(pid);
    audio.release.store(true, Ordering::SeqCst);
    tokio::time::timeout(Duration::from_secs(2), async {
        while audio.active.load(Ordering::SeqCst) != 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("held playback returned after release");
    send(&client, VoiceCommand::SetSpeed(150));
    // The saved speed is already 150, so a change published while playback is
    // still speaking would satisfy a speed-only wait. Idle is the condition.
    let after_playback_exit = state(&client, |s| {
        s.activity == VoiceActivity::Idle && s.speed_percent == 150
    })
    .await;
    assert_eq!(after_playback_exit.activity, VoiceActivity::Idle);
    stage("paced-idle");
    assert_eq!(audio.playbacks.load(Ordering::SeqCst), 1);
    // The saved speed stays after the message, for the next reading.
    assert_eq!(after_playback_exit.speed_percent, 150);
    send(&client, VoiceCommand::Remove);
    state(&client, |s| !s.installed).await;
    wait_until_gone(pid).await;
    shutdown(&client).await;
    assert!(!process_alive(pid));
    reap.0 = 0;
}

#[cfg(any(
    all(
        target_os = "macos",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ),
    all(target_os = "linux", target_arch = "x86_64")
))]
fn install_session_speaker(root: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt as _;
    let log = root.join("speech.log");
    let bin = asr_executable(root).with_file_name("sherpa-onnx-offline-tts");
    let log_literal = serde_json::to_string(&log.to_string_lossy().into_owned()).unwrap();
    let script = r#"#!/usr/bin/env python3
import json, os, sys, time
log = __LOG__
out = sys.stdout.buffer
inp = sys.stdin.buffer

def line():
    data = bytearray()
    while True:
        byte = inp.read(1)
        if not byte:
            return None
        if byte == b"\n":
            return bytes(data)
        data.extend(byte)

out.write(b"READY\n")
out.flush()
first = True
while True:
    header = line()
    if header is None or header == b"QUIT":
        break
    parts = header.split()
    if len(parts) != 3 or parts[0] != b"SYNTH":
        out.write(b"ERR\n")
        out.flush()
        continue
    speed = int(parts[1])
    count = int(parts[2])
    path = line()
    text = inp.read(count)
    if path is None or len(text) != count:
        out.write(b"ERR\n")
        out.flush()
        continue
    with open(log, "a", encoding="utf-8") as handle:
        handle.write(json.dumps({"pid": os.getpid(), "text": text.decode("utf-8"), "speed": speed}) + "\n")
        handle.flush()
    # Acknowledge before the optional pause or file touch. The parent waits on
    # this line before it plays, and a later stall must not hold that wait.
    out.write(b"OK\n")
    out.flush()
    if first:
        time.sleep(0.3)
        first = False
    try:
        open(path.decode("utf-8"), "ab").close()
    except OSError:
        pass
"#
    .replace("__LOG__", &log_literal);
    std::fs::write(&bin, &script).unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o700)).unwrap();
    // A replaced file whose size no longer matches the inventory is not installed.
    let installed = root.join("installed");
    let manifest = installed.join("inventory.json");
    let mut inventory: Vec<(String, u64)> =
        serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
    let name = bin
        .strip_prefix(&installed)
        .unwrap()
        .to_string_lossy()
        .replace('\\', "/");
    let new_len = u64::try_from(script.len()).unwrap();
    assert!(inventory.iter_mut().any(|(file, size)| {
        if file == &name {
            *size = new_len;
            true
        } else {
            false
        }
    }));
    std::fs::write(manifest, serde_json::to_vec(&inventory).unwrap()).unwrap();
    log
}

#[cfg(any(
    all(
        target_os = "macos",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ),
    all(target_os = "linux", target_arch = "x86_64")
))]
fn asr_executable(root: &Path) -> PathBuf {
    std::fs::read_dir(root.join("installed"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("sherpa-onnx-v2.0.3-")
        })
        .unwrap()
        .join("bin/sherpa-onnx-offline")
}

#[cfg(any(
    all(
        target_os = "macos",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ),
    all(target_os = "linux", target_arch = "x86_64")
))]
fn speech_log(path: &Path) -> Vec<serde_json::Value> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    text.lines()
        .filter(|line| !line.is_empty())
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[cfg(any(
    all(
        target_os = "macos",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ),
    all(target_os = "linux", target_arch = "x86_64")
))]
fn pid_of(line: &serde_json::Value) -> u32 {
    u32::try_from(line["pid"].as_u64().unwrap()).unwrap()
}

#[cfg(any(
    all(
        target_os = "macos",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ),
    all(target_os = "linux", target_arch = "x86_64")
))]
fn process_alive(pid: u32) -> bool {
    std::process::Command::new("kill")
        .args(["-0", &pid.to_string()])
        .status()
        .is_ok_and(|status| status.success())
}

#[cfg(any(
    all(
        target_os = "macos",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ),
    all(target_os = "linux", target_arch = "x86_64")
))]
async fn wait_lines(path: &Path, count: usize) -> Vec<serde_json::Value> {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let lines = speech_log(path);
            if lines.len() >= count {
                return lines;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| {
        panic!(
            "speech log did not reach {count} lines: {}",
            std::fs::read_to_string(path).unwrap_or_default()
        )
    })
}

#[cfg(any(
    all(
        target_os = "macos",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ),
    all(target_os = "linux", target_arch = "x86_64")
))]
async fn wait_until_gone(pid: u32) {
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    while process_alive(pid) && std::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        !process_alive(pid),
        "speech process {pid} was still running"
    );
}

#[cfg(any(
    all(
        target_os = "macos",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ),
    all(target_os = "linux", target_arch = "x86_64")
))]
struct Reap(u32);
#[cfg(any(
    all(
        target_os = "macos",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ),
    all(target_os = "linux", target_arch = "x86_64")
))]
impl Drop for Reap {
    fn drop(&mut self) {
        if std::thread::panicking() && self.0 != 0 {
            let _ = std::process::Command::new("kill")
                .args(["-9", &self.0.to_string()])
                .status();
        }
    }
}

#[cfg(any(
    all(
        target_os = "macos",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ),
    all(target_os = "linux", target_arch = "x86_64")
))]
struct HeldAudio {
    playbacks: AtomicUsize,
    active: AtomicUsize,
    release: std::sync::atomic::AtomicBool,
}
#[cfg(any(
    all(
        target_os = "macos",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ),
    all(target_os = "linux", target_arch = "x86_64")
))]
impl Default for HeldAudio {
    fn default() -> Self {
        Self {
            playbacks: AtomicUsize::new(0),
            active: AtomicUsize::new(0),
            release: std::sync::atomic::AtomicBool::new(false),
        }
    }
}
#[cfg(any(
    all(
        target_os = "macos",
        any(target_arch = "aarch64", target_arch = "x86_64")
    ),
    all(target_os = "linux", target_arch = "x86_64")
))]
impl AudioDevice for HeldAudio {
    fn record(
        &self,
        _: &Path,
        _: &Receiver<AudioControl>,
        _: Box<dyn Fn(sovra_core::voice::AudioInputStatus) + Send>,
    ) -> Result<Vec<PathBuf>, AudioError> {
        Err(AudioError::Device("held audio does not record".into()))
    }
    fn play(
        &self,
        _: &Path,
        controls: &Receiver<AudioControl>,
        ready: Box<dyn FnOnce() + Send>,
    ) -> Result<(), AudioError> {
        self.playbacks.fetch_add(1, Ordering::SeqCst);
        self.active.fetch_add(1, Ordering::SeqCst);
        ready();
        let started = std::time::Instant::now();
        loop {
            if self.release.load(Ordering::SeqCst) {
                break;
            }
            let stop = match controls.recv_timeout(Duration::from_millis(50)) {
                Ok(AudioControl::Pause | AudioControl::Resume) => false,
                Err(RecvTimeoutError::Timeout) => started.elapsed() > Duration::from_secs(20),
                Ok(AudioControl::Cancel | AudioControl::Finish)
                | Err(RecvTimeoutError::Disconnected) => true,
            };
            if stop {
                break;
            }
        }
        self.active.fetch_sub(1, Ordering::SeqCst);
        Ok(())
    }
}
