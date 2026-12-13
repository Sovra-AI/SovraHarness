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
async fn next(client: &Client) -> VoiceEvent {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Event::Voice(event) = client.events().recv().await.unwrap() {
                return event;
            }
        }
    })
    .await
    .unwrap()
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
