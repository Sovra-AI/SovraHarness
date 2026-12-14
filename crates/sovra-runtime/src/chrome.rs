//! One setup action for the visible Chrome helper, and the bridge that window
//! talks to. Sovra writes the connection and the helper folder. Chrome still
//! asks the person to confirm the helper once.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use base64::Engine;
use sha2::{Digest, Sha256};
#[cfg(not(unix))]
use sovra_core::chrome_helper::ChromeFuture;
use sovra_core::chrome_helper::{
    ChromeAction, ChromeControl, ChromeStatus, SetupGap, next_setup_step, screens_for,
};

const MANIFEST: &str = include_str!("../assets/chrome/extension/manifest.json");
const HOST_NAME: &str = "ai.sovra.chrome";

const FILES: &[(&str, &str)] = &[
    ("extension/manifest.json", MANIFEST),
    (
        "extension/page.js",
        include_str!("../assets/chrome/extension/page.js"),
    ),
    (
        "extension/panel.js",
        include_str!("../assets/chrome/extension/panel.js"),
    ),
    (
        "extension/panel.html",
        include_str!("../assets/chrome/extension/panel.html"),
    ),
    (
        "extension/panel.css",
        include_str!("../assets/chrome/extension/panel.css"),
    ),
    (
        "extension/worker.js",
        include_str!("../assets/chrome/extension/worker.js"),
    ),
    (
        "extension/launch.js",
        include_str!("../assets/chrome/extension/launch.js"),
    ),
    (
        "bridge/native.py",
        include_str!("../assets/chrome/bridge/native.py"),
    ),
    (
        "bridge/local.py",
        include_str!("../assets/chrome/bridge/local.py"),
    ),
];

pub(crate) struct ChromePaths {
    pub chrome_app: PathBuf,
    pub chrome_binary: PathBuf,
    pub config_dir: PathBuf,
    pub stage_dir: PathBuf,
}

pub(crate) fn user_paths() -> ChromePaths {
    let home = std::env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .map_or_else(|| PathBuf::from("."), PathBuf::from);
    platform_paths(&home)
}

#[cfg(target_os = "macos")]
fn platform_paths(home: &Path) -> ChromePaths {
    ChromePaths {
        chrome_app: PathBuf::from("/Applications/Google Chrome.app"),
        chrome_binary: PathBuf::from(
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        ),
        config_dir: home.join("Library/Application Support/Google/Chrome"),
        stage_dir: home.join("Library/Application Support/SovraHarness/chrome-helper"),
    }
}

#[cfg(target_os = "linux")]
fn platform_paths(home: &Path) -> ChromePaths {
    ChromePaths {
        chrome_app: PathBuf::from("/usr/bin/google-chrome"),
        chrome_binary: PathBuf::from("/usr/bin/google-chrome"),
        config_dir: home.join(".config/google-chrome"),
        stage_dir: home.join(".local/share/sovra/chrome-helper"),
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn platform_paths(home: &Path) -> ChromePaths {
    ChromePaths {
        chrome_app: home.join("AppData/Local/Google/Chrome/Application/chrome.exe"),
        chrome_binary: home.join("AppData/Local/Google/Chrome/Application/chrome.exe"),
        config_dir: home.join("AppData/Local/Google/Chrome/User Data"),
        stage_dir: home.join("AppData/Local/SovraHarness/chrome-helper"),
    }
}

fn chrome_installed(paths: &ChromePaths) -> bool {
    paths.chrome_app.is_dir() || paths.chrome_binary.is_file() || paths.chrome_app.is_file()
}

fn extension_id() -> Option<String> {
    let manifest: serde_json::Value = serde_json::from_str(MANIFEST).ok()?;
    let key = manifest.get("key")?.as_str()?;
    let bytes = base64::engine::general_purpose::STANDARD.decode(key).ok()?;
    let digest = Sha256::digest(bytes);
    Some(
        digest
            .iter()
            .take(16)
            .flat_map(|byte| [byte >> 4, byte & 0x0f])
            .map(|nibble| char::from(b'a' + nibble))
            .collect(),
    )
}

fn extension_loaded(config: &Path) -> bool {
    let Some(id) = extension_id() else {
        return false;
    };
    std::fs::read_to_string(config.join("Default/Preferences")).is_ok_and(|text| text.contains(&id))
        || config.join("Default/Extensions").join(id).is_dir()
}

fn host_registered(config: &Path) -> bool {
    config
        .join("NativeMessagingHosts")
        .join(format!("{HOST_NAME}.json"))
        .is_file()
}

fn observe(paths: &ChromePaths) -> ChromeStatus {
    ChromeStatus::from_step(next_setup_step(
        chrome_installed(paths),
        extension_loaded(&paths.config_dir),
        host_registered(&paths.config_dir),
    ))
}

/// Installs the helper folder and the connection, then names the one screen
/// still left. `open` receives each screen the person has to see.
pub(crate) fn prepare_with(paths: &ChromePaths, mut open: impl FnMut(&str)) -> ChromeStatus {
    if chrome_installed(paths) {
        if let Err(error) = stage(&paths.stage_dir) {
            tracing::warn!(%error, "could not prepare the Chrome helper folder");
        }
        if let Err(error) = write_host(&paths.stage_dir, &paths.config_dir) {
            tracing::warn!(%error, "could not connect the Chrome helper");
        }
    }
    let status = observe(paths);
    let folder = paths.stage_dir.display().to_string();
    for screen in screens_for(status.gap, &status.screen, &folder) {
        open(&screen);
    }
    status
}

pub(crate) fn prepare_for_user() -> ChromeStatus {
    let paths = user_paths();
    let installed = chrome_installed(&paths);
    prepare_with(&paths, |screen| launch(screen, installed))
}

fn stage(dir: &Path) -> std::io::Result<()> {
    for (relative, body) in FILES {
        let path = dir.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, body)?;
    }
    Ok(())
}

fn write_host(stage: &Path, config: &Path) -> std::io::Result<()> {
    let id = extension_id().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidData, "the helper has no id")
    })?;
    let hosts = config.join("NativeMessagingHosts");
    std::fs::create_dir_all(&hosts)?;
    let native = stage.join("bridge/native.py");
    let launcher = hosts.join(format!("{HOST_NAME}-host"));
    let script = format!(
        "#!/bin/sh\nPYTHON=$(command -v python3) || exit 1\nexec \"$PYTHON\" {} \"$@\"\n",
        shell_quote(&native)
    );
    write_private(&launcher, script.as_bytes(), 0o700)?;
    let manifest = serde_json::json!({
        "name": HOST_NAME,
        "description": "Sovra Chrome helper",
        "path": launcher,
        "type": "stdio",
        "allowed_origins": [format!("chrome-extension://{id}/")],
    });
    let body = serde_json::to_vec_pretty(&manifest).map_err(std::io::Error::other)?;
    write_private(&hosts.join(format!("{HOST_NAME}.json")), &body, 0o600)
}

fn shell_quote(path: &Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', "'\\''"))
}

fn write_private(path: &Path, body: &[u8], mode: u32) -> std::io::Result<()> {
    std::fs::write(path, body)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))?;
    }
    #[cfg(not(unix))]
    {
        let _ = mode;
    }
    Ok(())
}

fn launch(target: &str, chrome_installed: bool) {
    let result = launch_command(target, chrome_installed);
    match result {
        Ok(status) if status.success() => {}
        Ok(status) => {
            tracing::warn!(%status, target, "could not open the Chrome setup screen");
        }
        Err(error) => {
            tracing::warn!(%error, target, "could not open the Chrome setup screen");
        }
    }
}

#[cfg(target_os = "macos")]
fn launch_command(
    target: &str,
    chrome_installed: bool,
) -> std::io::Result<std::process::ExitStatus> {
    let mut command = std::process::Command::new("open");
    if chrome_installed && target.starts_with("chrome:") {
        command.arg("-a").arg("Google Chrome");
    }
    command.arg(target).status()
}

#[cfg(target_os = "linux")]
fn launch_command(
    target: &str,
    _chrome_installed: bool,
) -> std::io::Result<std::process::ExitStatus> {
    std::process::Command::new("xdg-open").arg(target).status()
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn launch_command(
    _target: &str,
    _chrome_installed: bool,
) -> std::io::Result<std::process::ExitStatus> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "this computer opens Chrome from its own installer",
    ))
}

fn not_connected(paths: &ChromePaths) -> String {
    let status = observe(paths);
    if status.gap == SetupGap::Ready {
        "Press Start in the Sovra Chrome panel, then ask again.".to_owned()
    } else {
        status.guide
    }
}

pub(crate) fn start(handle: &tokio::runtime::Handle) -> Arc<dyn ChromeControl> {
    #[cfg(unix)]
    {
        bridge::start(handle)
    }
    #[cfg(not(unix))]
    {
        let _ = handle;
        Arc::new(Idle)
    }
}

#[cfg(not(unix))]
#[derive(Debug)]
struct Idle;

#[cfg(not(unix))]
impl ChromeControl for Idle {
    fn perform(&self, _action: ChromeAction) -> ChromeFuture {
        let message = not_connected(&user_paths());
        Box::pin(async move { Err(message) })
    }
}

#[cfg(unix)]
mod bridge {
    use super::{ChromeAction, not_connected, user_paths};
    use sovra_core::chrome_helper::{ChromeControl, ChromeFuture};
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::UnixStream;

    const MAX_FRAME: usize = 64 * 1024;

    struct Job {
        action: ChromeAction,
        reply: tokio::sync::oneshot::Sender<Result<String, String>>,
    }

    #[derive(Debug)]
    pub(crate) struct Bridge {
        tx: tokio::sync::mpsc::Sender<Job>,
    }

    pub(crate) fn start(handle: &tokio::runtime::Handle) -> Arc<dyn ChromeControl> {
        let (tx, rx) = tokio::sync::mpsc::channel(4);
        drop(handle.spawn(serve(rx)));
        Arc::new(Bridge { tx })
    }

    impl ChromeControl for Bridge {
        fn perform(&self, action: ChromeAction) -> ChromeFuture {
            let tx = self.tx.clone();
            Box::pin(async move {
                let (reply, incoming) = tokio::sync::oneshot::channel();
                if tx.send(Job { action, reply }).await.is_err() {
                    return Err(not_connected(&user_paths()));
                }
                incoming
                    .await
                    .unwrap_or_else(|_| Err(not_connected(&user_paths())))
            })
        }
    }

    fn runtime_dir() -> std::path::PathBuf {
        std::env::var_os("SOVRA_CHROME_RUNTIME_DIR").map_or_else(
            || {
                let uid = nix::unistd::Uid::current().as_raw();
                std::path::PathBuf::from(format!("/tmp/sovra-chrome-{uid}"))
            },
            std::path::PathBuf::from,
        )
    }

    async fn serve(mut jobs: tokio::sync::mpsc::Receiver<Job>) {
        let dir = runtime_dir();
        if let Err(error) = std::fs::create_dir_all(&dir) {
            tracing::warn!(%error, "Chrome helper folder is unavailable");
            drain(jobs).await;
            return;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
        }
        let lock_path = dir.join("bridge.lock");
        let lock = match std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(&lock_path)
        {
            Ok(file) => file,
            Err(error) => {
                tracing::warn!(%error, "Chrome helper lock is unavailable");
                drain(jobs).await;
                return;
            }
        };
        if fs2::FileExt::try_lock_exclusive(&lock).is_err() {
            tracing::info!("Chrome helper is already connected for this user");
            drain(jobs).await;
            return;
        }
        let socket = dir.join("bridge.sock");
        let _ = std::fs::remove_file(&socket);
        let listener = match tokio::net::UnixListener::bind(&socket) {
            Ok(listener) => listener,
            Err(error) => {
                tracing::warn!(%error, "Chrome helper could not listen");
                drain(jobs).await;
                return;
            }
        };
        let mut peer: Option<UnixStream> = None;
        loop {
            let waiting_for_chrome = peer.is_none();
            tokio::select! {
                accepted = listener.accept(), if waiting_for_chrome => {
                    match accepted {
                        Ok((mut stream, _)) => {
                            if write_frame(&mut stream, &serde_json::json!({"ready": true})).await.is_ok() {
                                peer = Some(stream);
                            }
                        }
                        Err(error) => {
                            tracing::warn!(%error, "Chrome helper missed a connection");
                            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                        }
                    }
                }
                job = jobs.recv() => {
                    let Some(job) = job else { break };
                    peer = dispatch(peer, job).await;
                }
            }
        }
    }

    async fn drain(mut jobs: tokio::sync::mpsc::Receiver<Job>) {
        while let Some(job) = jobs.recv().await {
            let _ = job.reply.send(Err(not_connected(&user_paths())));
        }
    }

    async fn dispatch(peer: Option<UnixStream>, job: Job) -> Option<UnixStream> {
        let Some(mut stream) = peer else {
            let _ = job.reply.send(Err(not_connected(&user_paths())));
            return None;
        };
        let id = format!("{:x}", next_id());
        let message = action_message(&id, &job.action);
        if write_frame(&mut stream, &message).await.is_err() {
            let _ = job.reply.send(Err(not_connected(&user_paths())));
            return None;
        }
        let reply =
            tokio::time::timeout(std::time::Duration::from_secs(55), read_frame(&mut stream)).await;
        match reply {
            Ok(Ok(value))
                if value.get("id").and_then(|item| item.as_str()) == Some(id.as_str()) =>
            {
                if let Some(error) = value.get("error").and_then(|item| item.as_str()) {
                    let _ = job.reply.send(Err(error.to_owned()));
                } else {
                    let result = value
                        .get("result")
                        .map_or_else(|| value.to_string(), ToString::to_string);
                    let _ = job.reply.send(Ok(result));
                }
                Some(stream)
            }
            _ => {
                let _ = job.reply.send(Err(
                    "The page took too long. Press Start in the Sovra Chrome panel, then ask again."
                        .to_owned(),
                ));
                None
            }
        }
    }

    fn next_id() -> u64 {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        NEXT.fetch_add(1, Ordering::Relaxed)
    }

    fn action_message(id: &str, action: &ChromeAction) -> serde_json::Value {
        match action {
            ChromeAction::Open(url) => serde_json::json!({"id": id, "action": "open", "url": url}),
            ChromeAction::Snapshot => serde_json::json!({"id": id, "action": "snapshot"}),
            ChromeAction::Click(field) => {
                serde_json::json!({"id": id, "action": "click", "ref": field})
            }
            ChromeAction::Fill { field, text } => {
                serde_json::json!({"id": id, "action": "fill", "ref": field, "text": text})
            }
            ChromeAction::Scroll(direction) => {
                serde_json::json!({"id": id, "action": "scroll", "direction": direction})
            }
            ChromeAction::Stop => serde_json::json!({"id": id, "action": "stop"}),
        }
    }

    async fn write_frame(
        stream: &mut UnixStream,
        message: &serde_json::Value,
    ) -> std::io::Result<()> {
        let payload = serde_json::to_vec(message).map_err(std::io::Error::other)?;
        if payload.is_empty() || payload.len() > MAX_FRAME {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "message exceeds the bridge size limit",
            ));
        }
        let size = u32::try_from(payload.len())
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
        stream.write_all(&size.to_ne_bytes()).await?;
        stream.write_all(&payload).await?;
        stream.flush().await
    }

    async fn read_frame(stream: &mut UnixStream) -> std::io::Result<serde_json::Value> {
        let mut header = [0_u8; 4];
        stream.read_exact(&mut header).await?;
        let size = usize::try_from(u32::from_ne_bytes(header))
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
        if size == 0 || size > MAX_FRAME {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "invalid message size",
            ));
        }
        let mut payload = vec![0_u8; size];
        stream.read_exact(&mut payload).await?;
        serde_json::from_slice(&payload).map_err(std::io::Error::other)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn paths(root: &Path, chrome: bool) -> ChromePaths {
        let chrome_app = root.join("Google Chrome.app");
        if chrome {
            std::fs::create_dir_all(&chrome_app).expect("chrome app");
        }
        ChromePaths {
            chrome_binary: chrome_app.join("Contents/MacOS/Google Chrome"),
            chrome_app,
            config_dir: root.join("config"),
            stage_dir: root.join("stage"),
        }
    }

    fn banned(guide: &str) {
        let lower = guide.to_lowercase();
        assert!(!lower.contains("git clone"), "{guide}");
        assert!(!lower.contains("uv"), "{guide}");
        assert!(!lower.contains("mcpservers"), "{guide}");
        assert!(!lower.contains("developer mode"), "{guide}");
        assert!(!lower.contains("paste"), "{guide}");
    }

    #[test]
    fn missing_chrome_opens_the_download_page_and_writes_nothing() {
        let root = tempfile::tempdir().expect("temp");
        let paths = paths(root.path(), false);
        let mut opened = Vec::new();
        let status = prepare_with(&paths, |screen| opened.push(screen.to_owned()));
        assert_eq!(status.gap, SetupGap::Chrome);
        assert_eq!(status.screen, sovra_core::chrome_helper::CHROME_INSTALL_URL);
        assert_eq!(opened, vec![status.screen.clone()]);
        banned(&status.guide);
        assert!(
            !paths
                .config_dir
                .join("NativeMessagingHosts/ai.sovra.chrome.json")
                .exists()
        );
    }

    #[test]
    fn a_missing_extension_is_staged_and_chrome_extensions_opens() {
        let root = tempfile::tempdir().expect("temp");
        let paths = paths(root.path(), true);
        let mut opened = Vec::new();
        let status = prepare_with(&paths, |screen| opened.push(screen.to_owned()));
        assert_eq!(status.gap, SetupGap::Extension);
        assert_eq!(
            status.screen,
            sovra_core::chrome_helper::CHROME_EXTENSIONS_URL
        );
        assert_eq!(
            opened,
            vec![
                sovra_core::chrome_helper::CHROME_EXTENSIONS_URL.to_owned(),
                paths.stage_dir.display().to_string()
            ]
        );
        banned(&status.guide);
        assert!(paths.stage_dir.join("extension/page.js").is_file());
        let manifest = std::fs::read_to_string(
            paths
                .config_dir
                .join("NativeMessagingHosts/ai.sovra.chrome.json"),
        )
        .expect("host");
        assert!(manifest.contains("kdflemgijfaemnkcfpgfoknbddcgadgo"));
        assert!(!manifest.to_lowercase().contains("mcpservers"));
        assert!(!manifest.to_lowercase().contains("git clone"));
    }

    #[test]
    fn a_loaded_extension_with_no_host_becomes_ready_after_setup() {
        let root = tempfile::tempdir().expect("temp");
        let paths = paths(root.path(), true);
        let prefs = paths.config_dir.join("Default");
        std::fs::create_dir_all(&prefs).expect("profile");
        std::fs::write(
            prefs.join("Preferences"),
            r#"{"extensions":{"settings":{"kdflemgijfaemnkcfpgfoknbddcgadgo":{}}}}"#,
        )
        .expect("preferences");
        let mut opened = Vec::new();
        let status = prepare_with(&paths, |screen| opened.push(screen.to_owned()));
        assert_eq!(status.gap, SetupGap::Ready);
        assert_eq!(opened, Vec::<String>::new());
        banned(&status.guide);
        assert!(host_registered(&paths.config_dir));
    }
}
