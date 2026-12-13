//! Fixed local speech commands. No shell, server, telemetry, or model-supplied arguments.
use super::package;
use std::{
    path::Path,
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    },
    time::Duration,
};
use tokio::{io::AsyncReadExt as _, process::Command};

async fn run(mut command: Command, signal: &AtomicU8) -> Result<Vec<u8>, String> {
    command
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    let mut child = command.spawn().map_err(|_| {
        "The voice engine couldn't start. Remove Voice and download it again.".to_owned()
    })?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or("The voice engine couldn't open its output.")?
        .take(1_048_577);
    let mut output = Vec::new();
    let result = {
        let work = async {
            stdout
                .read_to_end(&mut output)
                .await
                .map_err(|_| "The voice engine stopped unexpectedly.".to_owned())?;
            if output.len() > 1_048_576 {
                return Err("The voice engine returned too much text.".into());
            }
            let status = child
                .wait()
                .await
                .map_err(|_| "Couldn't finish the voice request.".to_owned())?;
            if status.success() {
                Ok(())
            } else {
                Err(
                    "Voice couldn't process this message. Try a shorter recording or message."
                        .into(),
                )
            }
        };
        tokio::select! {
            result = tokio::time::timeout(Duration::from_secs(180), work) => result.unwrap_or_else(|_| Err("Voice took too long. Try a shorter recording or message.".into())),
            () = cancelled(signal) => Err("Voice stopped.".into()),
        }
    };
    if result.is_err() {
        let _ = child.kill().await;
        let _ = child.wait().await;
    }
    result.map(|()| output)
}

pub(super) async fn cancelled(signal: &AtomicU8) {
    while signal.load(Ordering::SeqCst) == crate::download::GO {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

pub(super) async fn transcribe(
    root: &Path,
    wav: &Path,
    signal: &Arc<AtomicU8>,
) -> Result<String, String> {
    let model = root.join("installed").join(package::WHISPER);
    let mut command = Command::new(package::executable(root, "sherpa-onnx-offline")?);
    command
        .arg("--print-args=false")
        .arg("--num-threads=2")
        .arg(format!(
            "--whisper-encoder={}",
            model.join("base-encoder.int8.onnx").display()
        ))
        .arg(format!(
            "--whisper-decoder={}",
            model.join("base-decoder.int8.onnx").display()
        ))
        .arg(format!(
            "--tokens={}",
            model.join("base-tokens.txt").display()
        ))
        .arg(wav);
    let output = run(command, signal).await?;
    let value: serde_json::Value = serde_json::from_slice(&output)
        .map_err(|_| "Voice couldn't understand this recording. Please try again.".to_owned())?;
    let text = value
        .get("text")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .trim();
    if text.is_empty() {
        return Err("I couldn't hear any words. Try speaking closer to the microphone.".into());
    }
    Ok(text.to_owned())
}

pub(super) async fn synthesize(
    root: &Path,
    text: &str,
    speed: u16,
    wav: &Path,
    signal: &Arc<AtomicU8>,
) -> Result<(), String> {
    let model = root.join("installed").join(package::KOKORO);
    let mut command = Command::new(package::executable(root, "sherpa-onnx-offline-tts")?);
    command
        .arg("--print-args=false")
        .arg("--num-threads=2")
        .arg("--sid=3")
        .arg(format!(
            "--kokoro-model={}",
            model.join("model.int8.onnx").display()
        ))
        .arg(format!(
            "--kokoro-voices={}",
            model.join("voices.bin").display()
        ))
        .arg(format!(
            "--kokoro-tokens={}",
            model.join("tokens.txt").display()
        ))
        .arg(format!(
            "--kokoro-lexicon={}",
            model.join("lexicon-us-en.txt").display()
        ))
        .arg(format!(
            "--kokoro-length-scale={}",
            100.0 / f64::from(speed)
        ))
        .arg(format!("--output-filename={}", wav.display()))
        // A leading space prevents words beginning with -- being parsed as flags.
        .arg(format!(" {text}"));
    run(command, signal).await?;
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[tokio::test]
    async fn cancelling_inference_kills_and_reaps_the_process() {
        let signal = Arc::new(AtomicU8::new(crate::download::GO));
        let mut command = Command::new("sleep");
        command.arg("60");
        let cancel = signal.clone();
        let task =
            tokio::runtime::Handle::current().spawn(async move { run(command, &cancel).await });
        tokio::task::yield_now().await;
        signal.store(crate::download::CANCEL, Ordering::SeqCst);
        let result = tokio::time::timeout(Duration::from_secs(2), task)
            .await
            .unwrap()
            .unwrap();
        assert!(result.is_err());
    }
}
