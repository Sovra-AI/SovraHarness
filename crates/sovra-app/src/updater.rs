//! The installer behind in-app updates: Velopack reading the GitHub Release feed
//! the release workflow publishes (`releases.<channel>.json`). Velopack checks each
//! package's hash before it is used, and applies it after Sovra has closed.
//!
//! Whether a newer `X.Y.Z` is on the feed is separate from whether this executable
//! already sits in a Velopack install. A source or dev build still learns about a
//! release. The first install lands in its own folder and the person's data
//! directory is never that folder. Wiring only; when and how to check is decided
//! in `sovra-core::updates`.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use sovra_core::updates::{AppUpdater, CheckResult, UpdateError, is_newer};
use velopack::locator::VelopackLocatorConfig;
use velopack::sources::{AutoSource, UpdateSource};
use velopack::{UpdateCheck, UpdateInfo, UpdateManager, VelopackAsset};

/// Where published versions live.
const FEED: &str = "https://github.com/Sovra-AI/SovraHarness";
const APP_ID: &str = "SovraHarness";
/// An extracted installer larger than this is refused.
const MAX_UPDATER_BYTES: u64 = 64 * 1024 * 1024;

/// An installed copy uses Velopack's own manager. Anything else still reads the
/// feed. On install, a published Linux package (the AppImage inside the nupkg,
/// with no `UpdateNix`) is extracted beside the data folder and launched. A
/// package that carries Velopack's updater is handed to that updater.
enum Engine {
    Installed(UpdateManager),
    Portable {
        feed: String,
        channel: String,
        stage: PathBuf,
    },
}

pub(crate) struct VelopackUpdater {
    engine: Engine,
    /// What the last check found, so download and install use the same release.
    found: Mutex<Option<UpdateInfo>>,
}

impl std::fmt::Debug for VelopackUpdater {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VelopackUpdater")
            .field("installed", &matches!(self.engine, Engine::Installed(_)))
            .finish_non_exhaustive()
    }
}

impl VelopackUpdater {
    /// `feed` overrides the published feed (a URL or a local folder), for trying
    /// a release before it is published.
    pub(crate) fn new(feed: Option<String>) -> Self {
        Self::open(feed, None, None)
    }

    /// `install` names the installed copy's folders instead of finding them from
    /// the running executable. `stage` is where a copy that is not installed
    /// lands its first install; tests pass a throwaway folder.
    fn open(
        feed: Option<String>,
        install: Option<VelopackLocatorConfig>,
        stage: Option<PathBuf>,
    ) -> Self {
        let feed = feed.unwrap_or_else(|| FEED.to_owned());
        if feed != FEED {
            tracing::warn!(%feed, "updates come from a feed other than the published one");
        }
        let engine = match UpdateManager::new(AutoSource::new(&feed), None, install.clone()) {
            Ok(manager) => Engine::Installed(manager),
            Err(error) => {
                tracing::info!(%error, "not a Velopack install; checking the feed anyway");
                let channel = install
                    .as_ref()
                    .and_then(manifest_channel)
                    .unwrap_or_else(|| packaged_channel().to_owned());
                let stage = stage
                    .or_else(|| install.as_ref().map(|item| item.RootAppDir.clone()))
                    .unwrap_or_else(default_stage);
                Engine::Portable {
                    feed,
                    channel,
                    stage,
                }
            }
        };
        Self {
            engine,
            found: Mutex::new(None),
        }
    }

    /// The installed-copy constructor tests use.
    fn located(feed: Option<String>, install: Option<VelopackLocatorConfig>) -> Self {
        Self::open(feed, install, None)
    }
}

impl AppUpdater for VelopackUpdater {
    fn availability(&self) -> Result<(), String> {
        // A missing install layout is not a reason to skip the feed. The check
        // reports a real failure in plain words if the feed cannot be read.
        Ok(())
    }

    fn pending(&self) -> Option<String> {
        match &self.engine {
            Engine::Installed(manager) => manager
                .get_update_pending_restart()
                .map(|asset| asset.Version),
            Engine::Portable { stage, .. } => pending_asset(stage).map(|asset| asset.Version),
        }
    }

    fn check(&self) -> Result<CheckResult, UpdateError> {
        match &self.engine {
            Engine::Installed(manager) => check_installed(manager, &self.found),
            Engine::Portable { feed, channel, .. } => check_portable(feed, channel, &self.found),
        }
    }

    fn download(
        &self,
        version: &str,
        progress: &(dyn Fn(u8) + Send + Sync),
    ) -> Result<(), UpdateError> {
        match &self.engine {
            Engine::Installed(manager) => {
                download_installed(manager, &self.found, version, progress)
            }
            Engine::Portable { feed, stage, .. } => {
                download_portable(feed, stage, &self.found, version, progress)
            }
        }
    }

    fn install_on_exit(&self, version: &str) -> Result<(), UpdateError> {
        match &self.engine {
            Engine::Installed(manager) => install_installed(manager, &self.found, version),
            Engine::Portable {
                feed,
                channel,
                stage,
            } => install_portable(feed, channel, stage, &self.found, version),
        }
    }
}

fn check_installed(
    manager: &UpdateManager,
    found: &Mutex<Option<UpdateInfo>>,
) -> Result<CheckResult, UpdateError> {
    let check = manager
        .check_for_updates()
        .map_err(|error| UpdateError(error.to_string()))?;
    let result = match check {
        UpdateCheck::UpdateAvailable(info) => {
            let version = info.TargetFullRelease.Version.clone();
            if let Ok(mut found) = found.lock() {
                *found = Some(*info);
            }
            CheckResult::Available { version }
        }
        UpdateCheck::NoUpdateAvailable | UpdateCheck::RemoteIsEmpty => CheckResult::UpToDate,
    };
    Ok(result)
}

fn download_installed(
    manager: &UpdateManager,
    found: &Mutex<Option<UpdateInfo>>,
    version: &str,
    progress: &(dyn Fn(u8) + Send + Sync),
) -> Result<(), UpdateError> {
    let info = remembered(found, version)
        .ok_or_else(|| UpdateError(format!("Sovra {version} was not found in the last check.")))?;
    let (sender, percents) = std::sync::mpsc::channel::<i16>();
    // Velopack reports progress on a channel while the download blocks this
    // thread; a scoped thread forwards it and ends when the download does.
    std::thread::scope(|scope| {
        scope.spawn(move || {
            for percent in percents {
                progress(u8::try_from(percent.clamp(0, 100)).unwrap_or(0));
            }
        });
        manager
            .download_updates(&info, Some(sender))
            .map_err(|error| UpdateError(error.to_string()))
    })
}

fn install_installed(
    manager: &UpdateManager,
    found: &Mutex<Option<UpdateInfo>>,
    version: &str,
) -> Result<(), UpdateError> {
    let asset: VelopackAsset = match remembered(found, version) {
        Some(info) => info.TargetFullRelease,
        None => manager
            .get_update_pending_restart()
            .filter(|asset| asset.Version == version)
            .ok_or_else(|| UpdateError(format!("Sovra {version} is not downloaded.")))?,
    };
    // Not `apply_updates_and_restart`: that ends the process at once, before
    // the window and the stores close. This one waits for Sovra to quit
    // normally (up to a minute), installs, and opens it again.
    manager
        .wait_exit_then_apply_updates(&asset, false, true, Vec::<String>::new())
        .map_err(|error| UpdateError(error.to_string()))
}

fn check_portable(
    feed: &str,
    channel: &str,
    found: &Mutex<Option<UpdateInfo>>,
) -> Result<CheckResult, UpdateError> {
    let source = AutoSource::new(feed);
    let listed = source
        .get_release_feed(channel, &velopack::bundle::Manifest::default(), "")
        .map_err(|error| UpdateError(error.to_string()))?;
    let Some(asset) = newest_release(&listed.Assets) else {
        return Ok(CheckResult::UpToDate);
    };
    let version = asset.Version.clone();
    if let Ok(mut found) = found.lock() {
        *found = Some(UpdateInfo {
            TargetFullRelease: asset,
            ..UpdateInfo::default()
        });
    }
    Ok(CheckResult::Available { version })
}

fn download_portable(
    feed: &str,
    stage: &Path,
    found: &Mutex<Option<UpdateInfo>>,
    version: &str,
    progress: &(dyn Fn(u8) + Send + Sync),
) -> Result<(), UpdateError> {
    let info = remembered(found, version)
        .ok_or_else(|| UpdateError(format!("Sovra {version} was not found in the last check.")))?;
    let asset = info.TargetFullRelease;
    let file_name = safe_file_name(&asset.FileName)
        .ok_or_else(|| UpdateError(format!("Sovra {version} came with an unusable file name.")))?;
    let packages = stage.join("packages");
    std::fs::create_dir_all(&packages)
        .map_err(|error| UpdateError(format!("Couldn't prepare the update folder. {error}")))?;
    let dest = packages.join(file_name);
    if dest.is_file() && verify_package(&dest, &asset).is_ok() {
        progress(100);
        return save_pending(stage, &asset);
    }
    let partial = dest.with_extension("partial");
    let source = AutoSource::new(feed);
    let (sender, percents) = std::sync::mpsc::channel::<i16>();
    let downloaded = std::thread::scope(|scope| {
        scope.spawn(move || {
            for percent in percents {
                progress(u8::try_from(percent.clamp(0, 100)).unwrap_or(0));
            }
        });
        source.download_release_entry(&asset, &partial, Some(sender))
    });
    if let Err(error) = downloaded {
        let _ = std::fs::remove_file(&partial);
        return Err(UpdateError(error.to_string()));
    }
    if let Err(error) = verify_package(&partial, &asset) {
        let _ = std::fs::remove_file(&partial);
        return Err(error);
    }
    std::fs::rename(&partial, &dest).map_err(|error| {
        UpdateError(format!(
            "Couldn't keep the download of Sovra {version}. {error}"
        ))
    })?;
    progress(100);
    save_pending(stage, &asset)
}

fn install_portable(
    feed: &str,
    channel: &str,
    stage: &Path,
    found: &Mutex<Option<UpdateInfo>>,
    version: &str,
) -> Result<(), UpdateError> {
    let asset = remembered(found, version)
        .map(|info| info.TargetFullRelease)
        .or_else(|| pending_asset(stage).filter(|asset| asset.Version == version))
        .ok_or_else(|| UpdateError(format!("Sovra {version} is not downloaded.")))?;
    let file_name = safe_file_name(&asset.FileName)
        .ok_or_else(|| UpdateError(format!("Sovra {version} came with an unusable file name.")))?;
    let package = stage.join("packages").join(file_name);
    if !package.is_file() {
        return Err(UpdateError(format!("Sovra {version} is not downloaded.")));
    }
    // The published Linux nupkg is the AppImage at lib/app/<id>.AppImage. It has
    // no UpdateNix, and the file is far larger than the updater-binary cap.
    if let Some(appimage) = place_appimage(&package, stage, version)? {
        launch_appimage(&appimage, version)?;
        return Ok(());
    }
    let updater = extract_updater(&package, stage, version)?;
    write_stub_manifest(stage, channel)?;
    let locator = VelopackLocatorConfig {
        RootAppDir: stage.to_path_buf(),
        UpdateExePath: updater,
        PackagesDir: stage.join("packages"),
        ManifestPath: stage.join("current").join("sq.version"),
        CurrentBinaryDir: stage.join("current"),
        IsPortable: true,
    };
    // The stub manifest exists only so Velopack will launch its updater. The
    // updater waits for this process, then replaces `stage` and opens Sovra.
    let manager =
        UpdateManager::new(AutoSource::new(feed), None, Some(locator)).map_err(|error| {
            UpdateError(format!(
                "Couldn't start the installer for Sovra {version}. {error}"
            ))
        })?;
    manager
        .wait_exit_then_apply_updates(&asset, false, true, Vec::<String>::new())
        .map_err(|error| {
            UpdateError(format!(
                "Couldn't start the installer for Sovra {version}. {error}"
            ))
        })
}

fn remembered(found: &Mutex<Option<UpdateInfo>>, version: &str) -> Option<UpdateInfo> {
    found
        .lock()
        .ok()
        .and_then(|found| found.clone())
        .filter(|info| info.TargetFullRelease.Version == version)
}

fn newest_release(assets: &[VelopackAsset]) -> Option<VelopackAsset> {
    let mut best: Option<&VelopackAsset> = None;
    for asset in assets {
        if !asset.Type.eq_ignore_ascii_case("Full") || !plain_version(&asset.Version) {
            continue;
        }
        best = match best {
            None => Some(asset),
            Some(current) if is_newer(&asset.Version, &current.Version) => Some(asset),
            Some(current) => Some(current),
        };
    }
    best.cloned()
}

/// `true` for a plain `X.Y.Z` (optional leading `v`). Anything else is ignored
/// so a bad feed cannot offer a downgrade or a pre-release.
fn plain_version(text: &str) -> bool {
    is_newer(text, "0.0.0") || text.trim().trim_start_matches('v') == "0.0.0"
}

fn verify_package(path: &Path, asset: &VelopackAsset) -> Result<(), UpdateError> {
    let size = std::fs::metadata(path)
        .map_err(|error| UpdateError(error.to_string()))?
        .len();
    if size != asset.Size {
        return Err(UpdateError(format!(
            "Sovra {} download was the wrong size.",
            asset.Version
        )));
    }
    if asset.SHA256.is_empty() {
        return Err(UpdateError(format!(
            "Sovra {} had no checksum, so it was not kept.",
            asset.Version
        )));
    }
    use sha2::Digest as _;
    let bytes = std::fs::read(path).map_err(|error| UpdateError(error.to_string()))?;
    let digest = sha2::Sha256::digest(&bytes);
    let got = hex(&digest);
    if !got.eq_ignore_ascii_case(&asset.SHA256) {
        let _ = std::fs::remove_file(path);
        return Err(UpdateError(format!(
            "Sovra {} download did not match its checksum.",
            asset.Version
        )));
    }
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0xf) as usize] as char);
    }
    out
}

fn save_pending(stage: &Path, asset: &VelopackAsset) -> Result<(), UpdateError> {
    let bytes = serde_json::to_vec(asset).map_err(|error| UpdateError(error.to_string()))?;
    let path = stage.join("pending.json");
    let mut file = std::fs::File::create(&path).map_err(|error| {
        UpdateError(format!(
            "Couldn't remember the download of Sovra {}. {error}",
            asset.Version
        ))
    })?;
    file.write_all(&bytes)
        .map_err(|error| UpdateError(error.to_string()))?;
    Ok(())
}

fn pending_asset(stage: &Path) -> Option<VelopackAsset> {
    let bytes = std::fs::read(stage.join("pending.json")).ok()?;
    let asset: VelopackAsset = serde_json::from_slice(&bytes).ok()?;
    let file_name = safe_file_name(&asset.FileName)?;
    stage
        .join("packages")
        .join(file_name)
        .is_file()
        .then_some(asset)
}

fn safe_file_name(name: &str) -> Option<&str> {
    let path = Path::new(name);
    (path.components().count() == 1).then_some(name)
}

fn write_stub_manifest(stage: &Path, channel: &str) -> Result<(), UpdateError> {
    let current = stage.join("current");
    std::fs::create_dir_all(&current)
        .map_err(|error| UpdateError(format!("Couldn't prepare the install folder. {error}")))?;
    let manifest = format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<package xmlns="http://schemas.microsoft.com/packaging/2010/07/nuspec.xsd">
  <metadata>
    <id>{APP_ID}</id>
    <title>Sovra</title>
    <version>0.0.1</version>
    <mainExe>sovra</mainExe>
    <channel>{channel}</channel>
  </metadata>
</package>
"#
    );
    std::fs::write(current.join("sq.version"), manifest)
        .map_err(|error| UpdateError(format!("Couldn't prepare the install folder. {error}")))
}

/// The published Linux package stores the application at `lib/app/<id>.AppImage`
/// and does not include `UpdateNix`. Place that file in `stage` (the app folder
/// beside the data directory) and return its path. `Ok(None)` means this package
/// has no AppImage, so the Velopack updater path still applies. The AppImage is
/// not subject to [`MAX_UPDATER_BYTES`]: the published file is about 150MB.
fn place_appimage(
    package: &Path,
    stage: &Path,
    version: &str,
) -> Result<Option<PathBuf>, UpdateError> {
    let file = std::fs::File::open(package).map_err(|error| UpdateError(error.to_string()))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|_| {
        UpdateError(format!(
            "Couldn't install Sovra {version}. The download could not be opened."
        ))
    })?;
    let mut found = None;
    for index in 0..archive.len() {
        let Ok(entry) = archive.by_index(index) else {
            continue;
        };
        if entry.is_dir() {
            continue;
        }
        let Ok(raw) = entry.name() else {
            continue;
        };
        if is_appimage_entry(raw.as_ref()) {
            found = Some(index);
            break;
        }
    }
    let Some(index) = found else {
        return Ok(None);
    };
    let mut entry = archive.by_index(index).map_err(|_| {
        UpdateError(format!(
            "Couldn't install Sovra {version}. The download could not be opened."
        ))
    })?;
    std::fs::create_dir_all(stage)
        .map_err(|error| UpdateError(format!("Couldn't prepare the install folder. {error}")))?;
    let dest = stage.join(format!("{APP_ID}.AppImage"));
    let partial = dest.with_extension("partial");
    let copied = (|| {
        let mut out = std::fs::File::create(&partial)?;
        std::io::copy(&mut entry, &mut out)?;
        out.flush()?;
        Ok::<(), std::io::Error>(())
    })();
    if let Err(error) = copied {
        let _ = std::fs::remove_file(&partial);
        return Err(UpdateError(format!(
            "Couldn't prepare Sovra {version}. {error}"
        )));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        if let Err(error) =
            std::fs::set_permissions(&partial, std::fs::Permissions::from_mode(0o755))
        {
            let _ = std::fs::remove_file(&partial);
            return Err(UpdateError(format!(
                "Couldn't prepare Sovra {version}. {error}"
            )));
        }
    }
    if let Err(error) = std::fs::rename(&partial, &dest) {
        let _ = std::fs::remove_file(&partial);
        return Err(UpdateError(format!(
            "Couldn't prepare Sovra {version}. {error}"
        )));
    }
    Ok(Some(dest))
}

fn is_appimage_entry(name: &str) -> bool {
    let normalized = name.replace('\\', "/");
    let normalized = normalized.trim_start_matches("./");
    normalized == format!("lib/app/{APP_ID}.AppImage")
}

/// Start the extracted AppImage once this process has exited, so the new copy
/// does not open chats while they are still being saved. The launcher is its
/// own process group: it survives Sovra quitting, then replaces itself with
/// the AppImage.
fn launch_appimage(path: &Path, version: &str) -> Result<(), UpdateError> {
    let pid = std::process::id().to_string();
    let appimage = path.to_string_lossy().to_string();
    let mut command = std::process::Command::new("sh");
    command
        .arg("-c")
        .arg("while kill -0 \"$1\" 2>/dev/null; do sleep 0.2; done; exec \"$2\"")
        .arg("sovra-appimage")
        .arg(&pid)
        .arg(&appimage)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        command.process_group(0);
    }
    command
        .spawn()
        .map_err(|error| UpdateError(format!("Couldn't start Sovra {version}. {error}")))?;
    Ok(())
}

/// The downloaded package carries Velopack's updater (`UpdateNix` / `UpdateMac`
/// / `Update.exe`). Pull that one file out so it can wait for Sovra to quit and
/// then apply the package. Nothing else in the archive is written here. An
/// AppImage is not this file: it is placed by [`place_appimage`] instead, and
/// entries larger than [`MAX_UPDATER_BYTES`] are not Velopack's updater.
fn extract_updater(package: &Path, stage: &Path, version: &str) -> Result<PathBuf, UpdateError> {
    let file = std::fs::File::open(package).map_err(|error| UpdateError(error.to_string()))?;
    let mut archive = zip::ZipArchive::new(file).map_err(|_| {
        UpdateError(format!(
            "Couldn't install Sovra {version}. The download could not be opened."
        ))
    })?;
    let names = updater_names();
    let mut chosen: Option<(usize, usize)> = None;
    for index in 0..archive.len() {
        let Ok(entry) = archive.by_index(index) else {
            continue;
        };
        if entry.is_dir() || entry.size() > MAX_UPDATER_BYTES {
            continue;
        }
        let Ok(raw) = entry.name() else {
            continue;
        };
        let Some(file_name) = Path::new(raw.as_ref())
            .file_name()
            .and_then(|name| name.to_str())
        else {
            continue;
        };
        let Some(preference) = names.iter().position(|name| *name == file_name) else {
            continue;
        };
        if chosen.is_none_or(|(best, _)| preference < best) {
            chosen = Some((preference, index));
        }
    }
    let Some((_, index)) = chosen else {
        return Err(UpdateError(format!(
            "Couldn't install Sovra {version}. The download has no installer in it."
        )));
    };
    let mut entry = archive.by_index(index).map_err(|_| {
        UpdateError(format!(
            "Couldn't install Sovra {version}. The download could not be opened."
        ))
    })?;
    let raw = entry.name().map_err(|_| {
        UpdateError(format!(
            "Couldn't install Sovra {version}. The download could not be opened."
        ))
    })?;
    let file_name = Path::new(raw.as_ref())
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| {
            UpdateError(format!(
                "Couldn't install Sovra {version}. The download has no installer in it."
            ))
        })?;
    let dest = stage.join(file_name);
    let mut out = std::fs::File::create(&dest).map_err(|error| {
        UpdateError(format!(
            "Couldn't prepare the installer for Sovra {version}. {error}"
        ))
    })?;
    std::io::copy(&mut entry, &mut out).map_err(|error| {
        UpdateError(format!(
            "Couldn't prepare the installer for Sovra {version}. {error}"
        ))
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o755)).map_err(
            |error| {
                UpdateError(format!(
                    "Couldn't prepare the installer for Sovra {version}. {error}"
                ))
            },
        )?;
    }
    Ok(dest)
}

fn updater_names() -> &'static [&'static str] {
    if cfg!(windows) {
        &["Update.exe"]
    } else if cfg!(target_os = "macos") {
        &["UpdateMac", "UpdateNix"]
    } else {
        &["UpdateNix", "UpdateMac"]
    }
}

/// The channel the release workflow publishes for this operating system.
fn packaged_channel() -> &'static str {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "osx",
        ("macos", "x86_64") => "osx-x64",
        ("windows", "aarch64") => "win-arm64",
        ("windows", _) => "win",
        ("linux", "aarch64") => "linux-arm64",
        ("linux", _) => "linux",
        _ => "linux",
    }
}

/// A first install from a source or dev build. Not the per-user data directory
/// (`~/.local/share/sovraharness` on Linux): Velopack replaces this folder.
fn default_stage() -> PathBuf {
    directories::BaseDirs::new()
        .map(|dirs| dirs.home_dir().join(".local").join("lib").join("sovra"))
        .unwrap_or_else(|| std::env::temp_dir().join("sovra-install"))
}

fn manifest_channel(install: &VelopackLocatorConfig) -> Option<String> {
    let text = std::fs::read_to_string(&install.ManifestPath).ok()?;
    xml_element(&text, "channel").filter(|channel| !channel.is_empty())
}

fn xml_element(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let rest = xml.get(start..)?;
    let end = rest.find(&close)?;
    Some(rest[..end].trim().to_owned())
}

#[cfg(all(test, unix))]
mod tests;
