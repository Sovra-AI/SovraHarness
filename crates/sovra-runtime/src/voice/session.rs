//! One resident speech process for a runtime session.
//!
//! The pinned `sherpa-onnx-offline-tts` executable synthesizes once and exits.
//! A speaker that prints `READY` and then accepts length-prefixed requests stays
//! up for every span and every later reading. When that executable is one-shot,
//! and the package's C library is present, a small helper from this crate
//! dlopens it. Callers fall back to [`super::engine::synthesize`] when neither
//! stays up.

use super::engine::cancelled;
use super::package;
use sovra_core::voice::ReadingVoice;
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    sync::atomic::{AtomicU8, Ordering},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader},
    process::{Child, ChildStdin, Command},
    sync::Mutex,
};

const PROBE: Duration = Duration::from_millis(400);
const MODEL_LOAD: Duration = Duration::from_secs(60);
const UTTERANCE: Duration = Duration::from_secs(180);

pub(super) struct SpeechEngine {
    current: Mutex<Option<SpeechSession>>,
    gate: Mutex<()>,
}

struct SpeechSession {
    accepts_voice: bool,
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<tokio::process::ChildStdout>,
}

impl SpeechEngine {
    pub(super) fn new() -> Self {
        Self {
            current: Mutex::new(None),
            gate: Mutex::new(()),
        }
    }

    /// Start the resident speaker once. A cancelled signal abandons a start
    /// that has not finished; it does not by itself retire a speaker already up.
    pub(super) async fn ensure(&self, root: &Path, signal: Option<&AtomicU8>) -> bool {
        loop {
            if self.usable().await {
                return true;
            }
            if signal.is_some_and(|signal| signal.load(Ordering::SeqCst) != crate::download::GO) {
                return false;
            }
            // Stop must be able to end a reading while another start is still
            // loading the model, so wait without sitting on the command loop.
            let Ok(_gate) = self.gate.try_lock() else {
                tokio::time::sleep(Duration::from_millis(20)).await;
                continue;
            };
            if self.usable().await {
                return true;
            }
            if signal.is_some_and(|signal| signal.load(Ordering::SeqCst) != crate::download::GO) {
                return false;
            }
            return match SpeechSession::open(root, signal).await {
                Ok(session) => {
                    *self.current.lock().await = Some(session);
                    true
                }
                Err(()) => false,
            };
        }
    }

    pub(super) async fn synthesize(
        &self,
        text: &str,
        speed: u16,
        voice: ReadingVoice,
        wav: &Path,
        signal: &AtomicU8,
    ) -> Result<(), String> {
        let mut guard = self.current.lock().await;
        let Some(session) = guard.as_mut() else {
            return Err("The voice engine stopped unexpectedly.".into());
        };
        let result = session.request(text, speed, voice, wav, signal).await;
        if result.is_err() && !session.alive() {
            drop(guard.take());
        }
        result
    }

    pub(super) async fn ready(&self, voice: ReadingVoice) -> bool {
        self.current.lock().await.as_mut().is_some_and(|session| {
            (session.accepts_voice || voice == ReadingVoice::Heart) && session.alive()
        })
    }

    async fn usable(&self) -> bool {
        let mut guard = self.current.lock().await;
        // try_wait needs a mutable child, which a pattern guard cannot borrow.
        let alive = guard.as_mut().is_some_and(SpeechSession::alive);
        if alive {
            return true;
        }
        *guard = None;
        false
    }

    pub(super) async fn shutdown(&self) {
        let _gate = self.gate.lock().await;
        if let Some(session) = self.current.lock().await.take() {
            session.shutdown().await;
        }
    }
}

impl SpeechSession {
    async fn open(root: &Path, signal: Option<&AtomicU8>) -> Result<Self, ()> {
        if let Ok(mut command) = speaker_command(root) {
            command.kill_on_drop(true);
            if let Ok(session) = handshake(command, PROBE, signal).await {
                return Ok(session);
            }
        }
        if signal.is_some_and(|signal| signal.load(Ordering::SeqCst) != crate::download::GO) {
            return Err(());
        }
        let Some(mut command) = helper_command(root) else {
            return Err(());
        };
        command.kill_on_drop(true);
        handshake(command, MODEL_LOAD, signal).await
    }

    fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    async fn request(
        &mut self,
        text: &str,
        speed: u16,
        voice: ReadingVoice,
        wav: &Path,
        signal: &AtomicU8,
    ) -> Result<(), String> {
        if signal.load(Ordering::SeqCst) != crate::download::GO {
            return Err("Voice stopped.".into());
        }
        let Some(path) = wav
            .to_str()
            .filter(|path| !path.is_empty() && !path.contains('\n'))
        else {
            return Err("Couldn't save temporary audio. Check free disk space.".into());
        };
        let bytes = text.as_bytes();
        let header = if self.accepts_voice {
            format!(
                "SYNTH {speed} {} {}\n{path}\n",
                voice.speaker_id(),
                bytes.len()
            )
        } else {
            format!("SYNTH {speed} {}\n{path}\n", bytes.len())
        };
        self.stdin
            .write_all(header.as_bytes())
            .await
            .map_err(|_| "The voice engine stopped unexpectedly.".to_owned())?;
        self.stdin
            .write_all(bytes)
            .await
            .map_err(|_| "The voice engine stopped unexpectedly.".to_owned())?;
        self.stdin
            .flush()
            .await
            .map_err(|_| "The voice engine stopped unexpectedly.".to_owned())?;
        // Finish this utterance even if Stop arrives. Dropping the read would
        // leave its OK line waiting, and the next request would consume it.
        let status = self.read_status().await;
        if signal.load(Ordering::SeqCst) != crate::download::GO {
            return Err("Voice stopped.".into());
        }
        status
    }

    async fn read_status(&mut self) -> Result<(), String> {
        let mut line = String::new();
        let got = tokio::time::timeout(UTTERANCE, self.stdout.read_line(&mut line))
            .await
            .map_err(|_| "Voice took too long. Try a shorter recording or message.".to_owned())?
            .map_err(|_| "The voice engine stopped unexpectedly.".to_owned())?;
        if got == 0 || line.len() > 1024 {
            return Err("The voice engine stopped unexpectedly.".into());
        }
        if line.starts_with("OK") {
            Ok(())
        } else {
            Err("Voice couldn't process this message. Try a shorter recording or message.".into())
        }
    }

    async fn shutdown(mut self) {
        let _ = self.stdin.write_all(b"QUIT\n").await;
        let _ = self.stdin.shutdown().await;
        let wait = self.child.wait();
        tokio::select! {
            _ = wait => {}
            () = tokio::time::sleep(Duration::from_millis(400)) => {
                let _ = self.child.kill().await;
                let _ = self.child.wait().await;
            }
        }
    }
}

async fn handshake(
    mut command: Command,
    limit: Duration,
    signal: Option<&AtomicU8>,
) -> Result<SpeechSession, ()> {
    let mut child = command.spawn().map_err(|_| ())?;
    let stdout = child.stdout.take().ok_or(())?;
    let stdin = child.stdin.take().ok_or(())?;
    let mut stdout = BufReader::new(stdout);
    let mut line = String::new();
    let read = async {
        tokio::time::timeout(limit, stdout.read_line(&mut line))
            .await
            .ok()
            .and_then(Result::ok)
    };
    let ready = match signal {
        Some(signal) => {
            tokio::select! {
                result = read => result,
                () = cancelled(signal) => None,
            }
        }
        None => read.await,
    };
    let accepts_voice = line.trim() == "READY 2";
    if ready.is_some_and(|n| n > 0 && (accepts_voice || line.trim() == "READY"))
        && matches!(child.try_wait(), Ok(None))
    {
        return Ok(SpeechSession {
            accepts_voice,
            child,
            stdin,
            stdout,
        });
    }
    let _ = child.kill().await;
    let _ = child.wait().await;
    Err(())
}

fn speaker_command(root: &Path) -> Result<Command, ()> {
    let program = package::executable(root, "sherpa-onnx-offline-tts").map_err(|_| ())?;
    let mut command = Command::new(program);
    configure(&mut command);
    Ok(command)
}

fn helper_command(root: &Path) -> Option<Command> {
    let library = c_api_library(root)?;
    let lib_dir = library.parent()?.to_path_buf();
    let model = root.join("installed").join(package::KOKORO);
    let model_file = model.join("model.int8.onnx");
    if !model_file.is_file() {
        return None;
    }
    let program = place_helper(root)?;
    let mut command = Command::new(program);
    configure(&mut command);
    command
        .env("DYLD_LIBRARY_PATH", &lib_dir)
        .env("LD_LIBRARY_PATH", &lib_dir)
        .env("SOVRA_TTS_LIB", &library)
        .env("SOVRA_TTS_LIB_DIR", &lib_dir)
        .env("SOVRA_TTS_MODEL", model_file)
        .env("SOVRA_TTS_VOICES", model.join("voices.bin"))
        .env("SOVRA_TTS_TOKENS", model.join("tokens.txt"))
        .env("SOVRA_TTS_LEXICON", model.join("lexicon-us-en.txt"))
        .env("SOVRA_TTS_THREADS", "2");
    Some(command)
}

fn configure(command: &mut Command) {
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    // The terminal that started Sovra may be closed while it reads aloud.
    crate::terminal::own_process_group(command);
}

fn c_api_library(root: &Path) -> Option<PathBuf> {
    let engine = package::engine()?.0;
    let name = if cfg!(windows) {
        "sherpa-onnx-c-api.dll"
    } else if cfg!(target_os = "macos") {
        "libsherpa-onnx-c-api.dylib"
    } else {
        "libsherpa-onnx-c-api.so"
    };
    let path = root.join("installed").join(engine).join("lib").join(name);
    path.is_file().then_some(path)
}

fn place_helper(root: &Path) -> Option<PathBuf> {
    let bytes = embedded_helper()?;
    let path = root.join(helper_name());
    if std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return None;
    }
    if std::fs::read(&path).ok().as_deref() != Some(bytes) {
        std::fs::write(&path, bytes).ok()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).ok()?;
        }
    }
    Some(path)
}

const fn helper_name() -> &'static str {
    if cfg!(windows) {
        "sovra-tts-session.exe"
    } else {
        "sovra-tts-session"
    }
}

#[cfg(tts_session)]
#[expect(
    clippy::unnecessary_wraps,
    reason = "a build without the helper returns None from the other function"
)]
fn embedded_helper() -> Option<&'static [u8]> {
    Some(include_bytes!(env!("SOVRA_TTS_SESSION")))
}

#[cfg(not(tts_session))]
fn embedded_helper() -> Option<&'static [u8]> {
    None
}
