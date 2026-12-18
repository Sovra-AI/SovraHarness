//! One setup action for the visible Chrome helper, and the bridge that window
//! talks to. Sovra installs Chrome when it is missing, writes the helper and
//! the connection, and loads the helper. The person does not finish that setup.

use std::path::{Path, PathBuf};
#[cfg(not(unix))]
use std::sync::Arc;

use base64::Engine;
use sha2::{Digest, Sha256};
#[cfg(not(unix))]
use sovra_core::chrome_helper::{ChromeAction, ChromeControl, ChromeFuture};
use sovra_core::chrome_helper::{ChromeStatus, next_setup_step, screens_for};

mod load;

const MANIFEST: &str = include_str!("../assets/chrome/extension/manifest.json");
const WORKER: &str = "extension/worker.js";
const HOST_NAME: &str = "ai.sovra.chrome";
/// Chrome starts Sovra with this flag to carry messages to the open Sovra.
pub const CHROME_RELAY_FLAG: &str = "--chrome-relay";
#[cfg(target_os = "macos")]
const CHROME_DMG_URL: &str =
    "https://dl.google.com/chrome/mac/universal/stable/GGRO/googlechrome.dmg";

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
];

pub(crate) struct ChromePaths {
    pub chrome_app: PathBuf,
    pub chrome_binary: PathBuf,
    pub config_dir: PathBuf,
    pub stage_dir: PathBuf,
    /// The Sovra program Chrome starts to carry messages.
    pub relay: PathBuf,
}

fn user_home() -> PathBuf {
    std::env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .map_or_else(|| PathBuf::from("."), PathBuf::from)
}

#[cfg(target_os = "macos")]
fn platform_paths(home: &Path) -> ChromePaths {
    ChromePaths {
        chrome_app: PathBuf::from("/Applications/Google Chrome.app"),
        chrome_binary: PathBuf::from(
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        ),
        config_dir: home.join("Library/Application Support/SovraHarness/chrome-profile"),
        stage_dir: home.join("Library/Application Support/SovraHarness/chrome-helper"),
        relay: relay_program(),
    }
}

#[cfg(target_os = "linux")]
fn platform_paths(home: &Path) -> ChromePaths {
    // The package adds the first name through the alternatives system, which
    // some distributions do not have.
    let chrome = [
        "/usr/bin/google-chrome",
        "/usr/bin/google-chrome-stable",
        "/opt/google/chrome/google-chrome",
    ]
    .into_iter()
    .map(PathBuf::from)
    .find(|path| path.is_file())
    .unwrap_or_else(|| PathBuf::from("/usr/bin/google-chrome"));
    ChromePaths {
        chrome_app: chrome.clone(),
        chrome_binary: chrome,
        config_dir: home.join(".local/share/sovra/chrome-profile"),
        stage_dir: home.join(".local/share/sovra/chrome-helper"),
        relay: relay_program(),
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn platform_paths(home: &Path) -> ChromePaths {
    ChromePaths {
        chrome_app: home.join("AppData/Local/Google/Chrome/Application/chrome.exe"),
        chrome_binary: home.join("AppData/Local/Google/Chrome/Application/chrome.exe"),
        config_dir: home.join("AppData/Local/SovraHarness/chrome-profile"),
        stage_dir: home.join("AppData/Local/SovraHarness/chrome-helper"),
        relay: relay_program(),
    }
}

fn relay_program() -> PathBuf {
    let program = std::env::var_os("SOVRA_CHROME_RELAY")
        .filter(|_| cfg!(test))
        .map(PathBuf::from)
        .or_else(|| std::env::current_exe().ok())
        .unwrap_or_else(|| PathBuf::from("sovra"));
    // Linux marks a program that was rebuilt or updated while it runs. The new
    // one is at the same place.
    match program
        .to_str()
        .and_then(|path| path.strip_suffix(" (deleted)"))
    {
        Some(path) => PathBuf::from(path),
        None => program,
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

fn host_registered(config: &Path) -> bool {
    config
        .join("NativeMessagingHosts")
        .join(format!("{HOST_NAME}.json"))
        .is_file()
}

fn observe(paths: &ChromePaths) -> ChromeStatus {
    let installed = chrome_installed(paths);
    // Chrome forgets the helper when it quits, and leaves its name behind in the
    // saved settings. Only the open window says whether the helper is there.
    let loaded = load::window_open(&paths.config_dir);
    let host = host_registered(&paths.config_dir);
    ChromeStatus::from_step(next_setup_step(installed, loaded, host))
}

/// Installs Chrome when this computer's official copy is missing, then the
/// helper and the connection. `open` receives nothing: setup does not hand a
/// page back to the person.
pub(crate) fn prepare_with(paths: &ChromePaths, mut open: impl FnMut(&str)) -> ChromeStatus {
    if may_download_chrome(paths)
        && let Err(error) = download_official_chrome(paths)
    {
        tracing::warn!(%error, "could not install Google Chrome");
    }
    if chrome_installed(paths) {
        let updated = stage(&paths.stage_dir).unwrap_or_else(|error| {
            tracing::warn!(%error, "could not prepare the Chrome helper folder");
            false
        });
        if let Err(error) = write_host(&paths.relay, &paths.config_dir) {
            tracing::warn!(%error, "could not connect the Chrome helper");
        }
        // An open window keeps the helper it started with.
        if (updated || !load::window_open(&paths.config_dir))
            && let Err(error) = load::load_helper(paths)
        {
            tracing::warn!(%error, "could not load the Chrome helper");
        }
    }
    let status = observe(paths);
    let folder = paths.stage_dir.display().to_string();
    for screen in screens_for(status.gap, &status.screen, &folder) {
        open(&screen);
    }
    status
}

/// Installs and finishes the Sovra Chrome plugin for `home`.
///
/// Chrome, the helper folder and the connection are decided from `home`. The
/// process home is not read, so a test can pass an isolated home.
pub fn install_chrome_plugin(home: &Path) -> ChromeStatus {
    prepare_with(&platform_paths(home), |_| {})
}

fn may_download_chrome(paths: &ChromePaths) -> bool {
    let official = if cfg!(target_os = "macos") {
        Path::new("/Applications/Google Chrome.app")
    } else if cfg!(target_os = "linux") {
        Path::new("/usr/bin/google-chrome")
    } else {
        return false;
    };
    !chrome_installed(paths) && paths.chrome_app == official
}

#[cfg(target_os = "macos")]
fn download_official_chrome(paths: &ChromePaths) -> std::io::Result<()> {
    download_mac_chrome(paths)
}

#[cfg(target_os = "linux")]
fn download_official_chrome(paths: &ChromePaths) -> std::io::Result<()> {
    linux::install(&paths.stage_dir)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn download_official_chrome(_paths: &ChromePaths) -> std::io::Result<()> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "Sovra cannot add Google Chrome on this computer",
    ))
}

#[cfg(target_os = "linux")]
mod linux;

#[cfg(target_os = "macos")]
fn download_mac_chrome(paths: &ChromePaths) -> std::io::Result<()> {
    if chrome_installed(paths) || !may_download_chrome(paths) {
        return Ok(());
    }
    std::fs::create_dir_all(&paths.stage_dir)?;
    record_contact(&paths.stage_dir, "dl.google.com")?;
    let dmg = paths.stage_dir.join("googlechrome.dmg");
    let status = std::process::Command::new("curl")
        .args(["-fsSL", "--proto", "=https", "-o"])
        .arg(&dmg)
        .arg(CHROME_DMG_URL)
        .status()?;
    if !status.success() {
        return Err(std::io::Error::other("could not fetch Google Chrome"));
    }
    if paths.chrome_app.exists() {
        return Ok(());
    }
    let mount = paths.stage_dir.join("chrome-mount");
    let _ = std::fs::remove_dir_all(&mount);
    std::fs::create_dir_all(&mount)?;
    let attached = std::process::Command::new("hdiutil")
        .args(["attach", "-nobrowse", "-readonly", "-mountpoint"])
        .arg(&mount)
        .arg(&dmg)
        .status()?;
    if !attached.success() {
        return Err(std::io::Error::other("could not open the Chrome installer"));
    }
    let source = mount.join("Google Chrome.app");
    let copied = if paths.chrome_app.exists() {
        true
    } else if source.is_dir() {
        std::process::Command::new("cp")
            .args(["-R"])
            .arg(&source)
            .arg(&paths.chrome_app)
            .status()
            .is_ok_and(|status| status.success())
    } else {
        false
    };
    let _ = std::process::Command::new("hdiutil")
        .args(["detach", "-force"])
        .arg(&mount)
        .status();
    if copied && chrome_installed(paths) {
        Ok(())
    } else {
        Err(std::io::Error::other("could not install Google Chrome"))
    }
}

pub(crate) fn record_contact(stage: &Path, host: &str) -> std::io::Result<()> {
    let path = stage.join("setup-contacts.txt");
    let mut existing = std::fs::read_to_string(&path).unwrap_or_default();
    if !existing.lines().any(|line| line == host) {
        existing.push_str(host);
        existing.push('\n');
        std::fs::write(path, existing)?;
    }
    Ok(())
}

pub(crate) fn record_launch_args(stage: &Path, args: &[String]) -> std::io::Result<()> {
    std::fs::create_dir_all(stage)?;
    let mut body = args.join("\n");
    body.push('\n');
    std::fs::write(stage.join("launch-args.txt"), body)
}

/// The helper's files as they go on disk. The background script is named after
/// its contents.
///
/// Chrome goes on running the background script it saved for this name, even
/// when the file or the helper's version number has changed. After an update,
/// the window would run the old script from the new folder.
fn helper_files() -> Vec<(String, String)> {
    let script = FILES
        .iter()
        .find(|(relative, _)| *relative == WORKER)
        .map_or("", |(_, body)| body);
    let digest = Sha256::digest(script.as_bytes());
    let mark = u32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]]);
    let name = format!("worker-{mark:08x}.js");
    FILES
        .iter()
        .map(|(relative, body)| match *relative {
            WORKER => (format!("extension/{name}"), (*body).to_owned()),
            "extension/manifest.json" => (
                (*relative).to_owned(),
                body.replace("\"worker.js\"", &format!("\"{name}\"")),
            ),
            _ => ((*relative).to_owned(), (*body).to_owned()),
        })
        .collect()
}

/// The helper on disk, which the open window was started with, is this version's.
#[cfg(unix)]
fn helper_is_current(dir: &Path) -> bool {
    helper_files()
        .iter()
        .all(|(relative, body)| holds(&dir.join(relative), body))
}

fn holds(path: &Path, body: &str) -> bool {
    std::fs::read(path).is_ok_and(|current| current == body.as_bytes())
}

/// Writes the helper. True when any file differed from what was there.
fn stage(dir: &Path) -> std::io::Result<bool> {
    let mut updated = false;
    for (relative, body) in helper_files() {
        let path = dir.join(relative);
        if holds(&path, &body) {
            continue;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, body)?;
        updated = true;
    }
    Ok(updated)
}

fn write_host(relay: &Path, config: &Path) -> std::io::Result<()> {
    let id = extension_id().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidData, "the helper has no id")
    })?;
    let hosts = config.join("NativeMessagingHosts");
    std::fs::create_dir_all(&hosts)?;
    let launcher = hosts.join(format!("{HOST_NAME}-host"));
    let script = format!(
        "#!/bin/sh\nexec {} {CHROME_RELAY_FLAG} \"$@\"\n",
        shell_quote(relay)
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

#[cfg(unix)]
mod bridge;
#[cfg(unix)]
mod relay;
#[cfg(unix)]
pub(crate) use bridge::start;
#[cfg(unix)]
pub use relay::run_chrome_relay;

#[cfg(not(unix))]
pub(crate) fn start(_handle: &tokio::runtime::Handle) -> Arc<Chrome> {
    Arc::new(Chrome)
}

#[cfg(not(unix))]
#[derive(Debug)]
pub(crate) struct Chrome;

#[cfg(not(unix))]
impl Chrome {
    pub(crate) async fn setup(&self) -> ChromeStatus {
        tokio::task::spawn_blocking(|| prepare_with(&platform_paths(&user_home()), |_| {}))
            .await
            .unwrap_or_else(|_| ChromeStatus::from_step(next_setup_step(false, false, false)))
    }
}

#[cfg(not(unix))]
impl ChromeControl for Chrome {
    fn perform(&self, _action: ChromeAction) -> ChromeFuture {
        let message = observe(&platform_paths(&user_home())).guide;
        Box::pin(async move { Err(message) })
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use sovra_core::chrome_helper::SetupGap;

    struct CloseWindow(PathBuf);

    impl Drop for CloseWindow {
        fn drop(&mut self) {
            load::close_window(&self.0);
        }
    }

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
            relay: PathBuf::from("/opt/sovra/sovra"),
        }
    }

    fn banned(guide: &str) {
        let lower = guide.to_lowercase();
        assert!(!lower.contains("git clone"), "{guide}");
        assert!(!lower.contains("uv"), "{guide}");
        assert!(!lower.contains("mcpservers"), "{guide}");
        assert!(!lower.contains("developer mode"), "{guide}");
        assert!(!lower.contains("paste"), "{guide}");
        assert!(!lower.contains("download"), "{guide}");
        assert!(!lower.contains("load unpacked"), "{guide}");
        assert!(!lower.contains("switch"), "{guide}");
        assert!(!lower.contains("set up chrome"), "{guide}");
    }

    #[test]
    fn the_manifest_starts_the_script_that_is_on_disk() {
        let root = tempfile::tempdir().expect("temp");
        assert!(!helper_is_current(root.path()));
        assert!(stage(root.path()).expect("written"));
        assert!(helper_is_current(root.path()));
        assert!(!stage(root.path()).expect("unchanged"));
        let extension = root.path().join("extension");
        let manifest = std::fs::read_to_string(extension.join("manifest.json")).expect("manifest");
        let manifest: serde_json::Value = serde_json::from_str(&manifest).expect("manifest");
        let script = manifest["background"]["service_worker"]
            .as_str()
            .expect("script");
        assert_ne!(script, "worker.js", "the name follows the contents");
        assert!(extension.join(script).is_file());
    }

    #[test]
    fn missing_chrome_opens_nothing_and_writes_nothing() {
        let root = tempfile::tempdir().expect("temp");
        let paths = paths(root.path(), false);
        assert!(!may_download_chrome(&paths));
        let mut opened = Vec::new();
        let status = prepare_with(&paths, |screen| opened.push(screen.to_owned()));
        assert_eq!(status.gap, SetupGap::Chrome);
        assert_eq!(status.screen, sovra_core::chrome_helper::CHROME_INSTALL_URL);
        assert_eq!(opened, Vec::<String>::new());
        banned(&status.guide);
        assert!(
            !paths
                .config_dir
                .join("NativeMessagingHosts/ai.sovra.chrome.json")
                .exists()
        );
        assert!(!paths.stage_dir.join("googlechrome.dmg").exists());
    }

    #[test]
    fn a_missing_extension_is_staged_without_opening_a_page() {
        let root = tempfile::tempdir().expect("temp");
        let paths = paths(root.path(), true);
        let mut opened = Vec::new();
        let status = prepare_with(&paths, |screen| opened.push(screen.to_owned()));
        assert_eq!(status.gap, SetupGap::Extension);
        assert_eq!(
            status.screen,
            sovra_core::chrome_helper::CHROME_EXTENSIONS_URL
        );
        assert_eq!(opened, Vec::<String>::new());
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
    fn setup_refuses_the_daily_profile_and_forbidden_launch_flags() {
        let daily = Path::new("/Users/someone/Library/Application Support/Google/Chrome");
        let sovra =
            Path::new("/Users/someone/Library/Application Support/SovraHarness/chrome-profile");
        assert!(!load::profile_allowed(daily));
        assert!(load::profile_allowed(sovra));
        let args = load::launch_arguments(sovra, 9);
        assert!(load::forbidden_flag(&args).is_none());
        assert!(args.iter().any(|arg| arg == "--remote-debugging-port=9"));
        let mut blocked = args;
        blocked.push("--load-extension=/tmp/helper".to_owned());
        assert_eq!(load::forbidden_flag(&blocked), Some("--load-extension"));
    }

    #[test]
    fn a_saved_helper_without_its_window_is_not_ready() {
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
        assert_eq!(status.gap, SetupGap::Extension);
        assert_eq!(opened, Vec::<String>::new());
        banned(&status.guide);
        assert!(host_registered(&paths.config_dir));
        assert!(!load::window_open(&paths.config_dir));
    }

    #[test]
    fn install_chrome_plugin_on_an_isolated_home_finishes_without_an_outside_model() {
        let binary = Path::new("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome");
        if !binary.is_file() {
            eprintln!("chrome-plugin-model skipped: Google Chrome is not on this computer");
            return;
        }
        let home = tempfile::tempdir().expect("temp");
        let status = install_chrome_plugin(home.path());
        let profile = home
            .path()
            .join("Library/Application Support/SovraHarness/chrome-profile");
        let _close = CloseWindow(profile.clone());
        let stage = home
            .path()
            .join("Library/Application Support/SovraHarness/chrome-helper");
        let contacts =
            std::fs::read_to_string(stage.join("setup-contacts.txt")).unwrap_or_default();
        let args = std::fs::read_to_string(stage.join("launch-args.txt")).unwrap_or_default();
        let host = profile.join("NativeMessagingHosts/ai.sovra.chrome.json");
        let running = load::window_open(&profile);
        eprintln!(
            "CHROME_PLUGIN_MODEL gap={:?} host={} contacts={} forbidden={} running={} profile=sovra-chrome-profile",
            status.gap,
            host.is_file(),
            contacts.trim(),
            load::forbidden_flag(&args.lines().map(str::to_owned).collect::<Vec<_>>())
                .unwrap_or("none"),
            running
        );
        assert_eq!(status.gap, SetupGap::Ready);
        assert!(
            running,
            "the Sovra Chrome window stays open and is the one Sovra drives"
        );
        assert!(
            args.contains("user-data-dir=") && args.contains("SovraHarness/chrome-profile"),
            "Chrome was launched with the Sovra profile"
        );
        banned(&status.guide);
        assert!(binary.is_file());
        assert!(host.is_file());
        for host_name in [
            "api.openai.com",
            "api.anthropic.com",
            "generativelanguage.googleapis.com",
            "api.x.ai",
            "api.groq.com",
            "openrouter.ai",
        ] {
            assert!(
                !contacts.contains(host_name),
                "install contacted {host_name}"
            );
            assert!(!args.contains(host_name), "launch names {host_name}");
        }
        assert!(contacts.lines().any(|line| line == "127.0.0.1"));
        assert!(
            load::forbidden_flag(&args.lines().map(str::to_owned).collect::<Vec<_>>()).is_none()
        );
        assert!(!args.contains("--enable-automation"));
        assert!(!args.contains("--load-extension"));
        assert!(!args.contains("--enable-unsafe-extension-debugging"));
        load::close_window(&profile);
    }
}
