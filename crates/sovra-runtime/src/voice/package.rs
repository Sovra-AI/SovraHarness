//! Pinned official voice package. No model or neural runtime is linked into Sovra.

use crate::download::{self, Fetched, Wanted};
use sha2::{Digest as _, Sha256};
use sovra_core::voice::VoiceSetupStage;
use std::{
    io::Read as _,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    },
};

pub(super) const REVISION: &str = "sherpa-2.0.3-whisper-base-kokoro-1.0-int8-v1";
pub(super) const WHISPER: &str = "sherpa-onnx-whisper-base";
pub(super) const KOKORO: &str = "kokoro-int8-multi-lang-v1_0";

pub(super) fn engine() -> Option<(&'static str, u64, &'static str)> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => Some((
            "sherpa-onnx-v2.0.3-osx-arm64-shared",
            21_914_267,
            "14afb4ed15dc4f376c69be5a795039824e47f5ffcfc2488556f796ecaf420d07",
        )),
        ("macos", "x86_64") => Some((
            "sherpa-onnx-v2.0.3-osx-x64-shared",
            24_628_586,
            "8fdd4f2c4dcda061437f68b292ebee9f3be1f3ab0f533cbbd20be9730dae68f0",
        )),
        ("linux", "x86_64") => Some((
            "sherpa-onnx-v2.0.3-linux-x64-shared",
            29_936_514,
            "615b1bf0140bf09051c15fde6579e48543696352ebd477217d2e69b49d9aec13",
        )),
        ("windows", "x86_64") => Some((
            "sherpa-onnx-v2.0.3-win-x64-shared-MT-Release",
            32_180_449,
            "1d2414ac8921f718ba3188782f80475f525a3d82eeb59cef75ceb9360fbf8182",
        )),
        _ => None,
    }
}

pub(super) fn files() -> Option<Vec<Wanted>> {
    let (name, size, digest) = engine()?;
    Some(
        [
            ("v2.0.3", name, size, digest),
            (
                "asr-models",
                WHISPER,
                207_557_382,
                "911b2083efd7c0dca2ac3b358b75222660dc09fb716d64fbfc417ba6c99ff3de",
            ),
            (
                "tts-models",
                KOKORO,
                132_353_410,
                "72c347230107ef8a31098ec4d468a605244beef5f1ed00db97efa13518800653",
            ),
        ]
        .into_iter()
        .map(|(tag, name, bytes, sha256)| Wanted {
            url: format!(
                "https://github.com/k2-fsa/sherpa-onnx/releases/download/{tag}/{name}.tar.bz2"
            ),
            name: format!("{name}.tar.bz2"),
            bytes,
            sha256: sha256.into(),
        })
        .collect(),
    )
}

pub(super) fn executable(root: &Path, name: &str) -> Result<PathBuf, String> {
    let engine = engine()
        .ok_or("Voice is not available for this computer yet.")?
        .0;
    let extension = if cfg!(windows) { ".exe" } else { "" };
    Ok(root
        .join("installed")
        .join(engine)
        .join("bin")
        .join(format!("{name}{extension}")))
}

pub(super) fn ready(root: &Path) -> bool {
    let installed = root.join("installed");
    if !std::fs::symlink_metadata(&installed)
        .is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink())
        || !std::fs::read_to_string(installed.join(download::MARKER)).is_ok_and(|v| v == REVISION)
    {
        return false;
    }
    let manifest = installed.join("inventory.json");
    if !std::fs::symlink_metadata(&manifest).is_ok_and(|m| m.is_file() && m.len() <= 2_000_000) {
        return false;
    }
    let Ok(bytes) = std::fs::read(manifest) else {
        return false;
    };
    let Ok(inventory) = serde_json::from_slice::<Vec<(String, u64)>>(&bytes) else {
        return false;
    };
    let Some((engine, _, _)) = engine() else {
        return false;
    };
    let extension = if cfg!(windows) { ".exe" } else { "" };
    let required = [
        format!("{engine}/bin/sherpa-onnx-offline{extension}"),
        format!("{engine}/bin/sherpa-onnx-offline-tts{extension}"),
        format!("{WHISPER}/base-encoder.int8.onnx"),
        format!("{WHISPER}/base-decoder.int8.onnx"),
        format!("{WHISPER}/base-tokens.txt"),
        format!("{KOKORO}/model.int8.onnx"),
        format!("{KOKORO}/tokens.txt"),
        format!("{KOKORO}/voices.bin"),
        format!("{KOKORO}/lexicon-us-en.txt"),
    ];
    required.iter().all(|name| {
        inventory
            .iter()
            .any(|(file, size)| file == name && *size > 0)
    }) && inventory.len() <= 4096
        && inventory.iter().all(|(name, size)| {
            safe_relative(Path::new(name))
                && std::fs::symlink_metadata(installed.join(name))
                    .is_ok_and(|m| m.is_file() && m.len() == *size)
        })
}

pub(super) async fn install(
    root: PathBuf,
    signal: Arc<AtomicU8>,
    progress: impl Fn(u64) + Sync,
    stage: impl Fn(VoiceSetupStage) + Send + Sync + 'static,
) -> Result<(), String> {
    let files = files().ok_or("Voice is not available for this computer yet.")?;
    let folder = root.clone();
    tokio::task::spawn_blocking(move || {
        crate::private_storage::private_directory(&folder)?;
        let free = fs2::available_space(&folder)
            .map_err(|_| "Couldn't check free disk space.".to_owned())?;
        if free < 1_500_000_000 {
            return Err(
                "Voice needs 1.5 GB of free space to install. Free some space and try again."
                    .into(),
            );
        }
        Ok::<(), String>(())
    })
    .await
    .map_err(|_| "Voice setup stopped.".to_owned())??;
    let archives = root.join("downloads");
    if !tokio::fs::try_exists(&archives)
        .await
        .map_err(|_| "Couldn't inspect downloaded voice files.".to_owned())?
    {
        let client = reqwest::Client::builder()
            .user_agent("Sovra voice setup")
            .connect_timeout(std::time::Duration::from_secs(20))
            .build()
            .map_err(|_| "Couldn't start the voice download.".to_owned())?;
        match download::fetch(
            &client,
            &files,
            REVISION,
            &root.join("partial"),
            &archives,
            &signal,
            &progress,
        )
        .await
        {
            Fetched::Done => {}
            Fetched::Paused(_) | Fetched::Cancelled => {
                return Err("Voice download paused. Choose Download to continue.".into());
            }
            Fetched::Failed(error) => return Err(error),
        }
    }
    progress(files.iter().map(|file| file.bytes).sum());
    tokio::task::spawn_blocking(move || unpack(&root, &files, &signal, &stage))
        .await
        .map_err(|_| "Voice setup stopped.".to_owned())?
}

fn safe_relative(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
}

fn unpack(
    root: &Path,
    files: &[Wanted],
    signal: &AtomicU8,
    stage: &impl Fn(VoiceSetupStage),
) -> Result<(), String> {
    stage(VoiceSetupStage::Checking);
    let staged = root.join("unpacking");
    if staged.exists() {
        std::fs::remove_dir_all(&staged).map_err(|error| io_error(&error))?;
    }
    crate::private_storage::private_directory(&staged)?;
    for file in files {
        // Cached archives are rechecked too, before any executable is unpacked.
        let path = root.join("downloads").join(&file.name);
        let mut source = std::fs::File::open(&path).map_err(|error| io_error(&error))?;
        let mut hash = Sha256::new();
        let mut buffer = vec![0u8; 1024 * 1024];
        loop {
            if signal.load(Ordering::SeqCst) != download::GO {
                return Err("Voice setup paused. Choose Download to continue.".into());
            }
            let count = source.read(&mut buffer).map_err(|error| io_error(&error))?;
            if count == 0 {
                break;
            }
            hash.update(&buffer[..count]);
        }
        let digest = format!("{:x}", hash.finalize());
        if digest != file.sha256 {
            std::fs::remove_dir_all(root.join("downloads")).map_err(|error| io_error(&error))?;
            return Err(
                "The voice download did not match its safety check. Download it again.".into(),
            );
        }
    }
    let mut inventory = Vec::new();
    let mut total = 0u64;
    for (index, file) in files.iter().enumerate() {
        stage(VoiceSetupStage::Installing {
            completed: index,
            total: files.len(),
        });
        let path = root.join("downloads").join(&file.name);
        let reader = bzip2_rs::DecoderReader::new(
            std::fs::File::open(&path).map_err(|error| io_error(&error))?,
        );
        let mut archive = tar::Archive::new(CancellableRead { reader, signal });
        for entry in archive.entries().map_err(|error| io_error(&error))? {
            if signal.load(Ordering::SeqCst) != download::GO {
                return Err("Voice setup paused. Choose Download to continue.".into());
            }
            let mut entry = entry.map_err(|error| io_error(&error))?;
            let path = entry.path().map_err(|error| io_error(&error))?.into_owned();
            if !safe_relative(&path) {
                return Err("The voice package contains an unsafe path.".into());
            }
            if entry.header().entry_type().is_dir() {
                continue;
            }
            if !entry.header().entry_type().is_file() {
                return Err("The voice package contains an unsupported file.".into());
            }
            // v2 no longer uses eSpeak. Do not install its unused legacy data,
            // duplicate float models, sample recordings, or unrelated executables.
            let name = path.to_string_lossy();
            if name.contains("/espeak-ng-data/")
                || name.contains("/dict/")
                || name.contains("/test_wavs/")
                || name.ends_with("base-encoder.onnx")
                || name.ends_with("base-decoder.onnx")
            {
                continue;
            }
            if name.contains("/bin/")
                && !name.ends_with("sherpa-onnx-offline")
                && !name.ends_with("sherpa-onnx-offline.exe")
                && !name.ends_with("sherpa-onnx-offline-tts")
                && !name.ends_with("sherpa-onnx-offline-tts.exe")
                && !name.ends_with(".dll")
            {
                continue;
            }
            let size = entry.size();
            total = total.saturating_add(size);
            if total > 1_000_000_000 || inventory.len() >= 4096 {
                return Err("The voice package is larger than expected.".into());
            }
            let destination = staged.join(&path);
            if let Some(parent) = destination.parent() {
                std::fs::create_dir_all(parent).map_err(|error| io_error(&error))?;
            }
            entry
                .unpack(&destination)
                .map_err(|error| io_error(&error))?;
            inventory.push((path.to_string_lossy().into_owned(), size));
        }
    }
    for (name, contents) in [
        (
            "VOICE-NOTICE.md",
            include_str!("../../../../plugins/voice/NOTICE.md"),
        ),
        (
            "LICENSE-sherpa.txt",
            include_str!("../../../../plugins/voice/LICENSE-sherpa.txt"),
        ),
        (
            "LICENSE-Whisper.txt",
            include_str!("../../../../plugins/voice/LICENSE-Whisper.txt"),
        ),
        (
            "LICENSE-Kokoro.txt",
            include_str!("../../../../plugins/voice/LICENSE-Kokoro.txt"),
        ),
        (
            "LICENSE-ONNX-Runtime.txt",
            include_str!("../../../../plugins/voice/LICENSE-ONNX-Runtime.txt"),
        ),
    ] {
        std::fs::write(staged.join(name), contents).map_err(|error| io_error(&error))?;
        inventory.push((name.to_owned(), contents.len() as u64));
    }
    std::fs::write(
        staged.join("inventory.json"),
        serde_json::to_vec(&inventory).map_err(|_| "Couldn't save voice inventory.")?,
    )
    .map_err(|error| io_error(&error))?;
    std::fs::write(staged.join(download::MARKER), REVISION).map_err(|error| io_error(&error))?;
    if signal.load(Ordering::SeqCst) != download::GO {
        return Err("Voice setup paused. Choose Download to continue.".into());
    }
    let installed = root.join("installed");
    if installed.exists() {
        std::fs::remove_dir_all(&installed).map_err(|error| io_error(&error))?;
    }
    std::fs::rename(staged, installed).map_err(|error| io_error(&error))?;
    if !ready(root) {
        return Err("The voice package is incomplete. Remove its downloads and try again.".into());
    }
    Ok(())
}

struct CancellableRead<'a, R> {
    reader: R,
    signal: &'a AtomicU8,
}
impl<R: std::io::Read> std::io::Read for CancellableRead<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        if self.signal.load(Ordering::SeqCst) != download::GO {
            // Interrupted is retried by read_exact; cancellation must end extraction.
            return Err(std::io::Error::other("Voice setup cancelled"));
        }
        self.reader.read(buffer)
    }
}

fn io_error(error: &std::io::Error) -> String {
    format!(
        "Couldn't save voice files ({}). Check free disk space and try again.",
        error.kind()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_archive_escape_and_partial_installation() {
        for path in ["../escape", "/outside", "model/../../escape", ""] {
            assert!(!safe_relative(Path::new(path)));
        }
        assert!(safe_relative(Path::new("model/tokens.txt")));
        let root = tempfile::tempdir().unwrap();
        assert!(!ready(root.path()));
        std::fs::create_dir(root.path().join("installed")).unwrap();
        std::fs::write(
            root.path().join("installed").join(download::MARKER),
            REVISION,
        )
        .unwrap();
        assert!(!ready(root.path()));
    }
}
