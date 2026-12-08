//! Runs the formatter `OpenCode` would run after the Code helper edits or writes a
//! file: the first built-in (or configured) formatter for the file's extension whose
//! tool this project actually has. Detection is probed once per session and formatter,
//! the command runs in the project folder with no terminal, and a failure only leaves
//! the file as the helper wrote it.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use sovra_core::code::{Detection, Formatter, FormatterConfig, command_line, formatters_for};

/// A formatter that runs longer than this is stopped; the file stays as written.
const FORMAT_TIMEOUT: Duration = Duration::from_secs(30);
/// `--help` probes are quick or not worth waiting for.
const PROBE_TIMEOUT: Duration = Duration::from_secs(10);
/// Marker and manifest files larger than this aren't read for detection.
const MAX_MARKER_BYTES: u64 = 1024 * 1024;

/// Whether a formatter applies here, once probed.
#[derive(Debug, Clone)]
enum Resolved {
    Unavailable,
    /// `program` replaces the command's first word when the probe resolved one.
    Available {
        program: Option<String>,
    },
}

/// One session's formatter setting and what its probes found.
#[derive(Debug)]
pub(super) struct Formatters {
    current: Mutex<Arc<Settings>>,
    /// The login-shell environment the helper's own commands run with. Without
    /// it a formatter installed through a shell profile (Homebrew, cargo, nvm)
    /// is "not found" whenever Sovra was started from a desktop icon.
    environment: Option<crate::terminal::LoginEnvironment>,
}

/// Where tools are looked up and what a formatter process starts with.
#[derive(Debug, Default)]
struct ToolEnvironment {
    search_path: Option<OsString>,
    variables: Vec<(OsString, OsString)>,
}

#[derive(Debug)]
struct Settings {
    config: FormatterConfig,
    resolved: Mutex<HashMap<String, Resolved>>,
}

impl Formatters {
    pub(super) fn new(config: FormatterConfig) -> Self {
        Self {
            current: Mutex::new(Arc::new(Settings {
                config,
                resolved: Mutex::new(HashMap::new()),
            })),
            environment: None,
        }
    }

    /// Looks tools up, and runs them, with the login-shell environment.
    pub(super) fn with_environment(
        mut self,
        environment: Option<crate::terminal::LoginEnvironment>,
    ) -> Self {
        self.environment = environment;
        self
    }

    async fn tool_environment(&self) -> ToolEnvironment {
        match &self.environment {
            Some(environment) => ToolEnvironment {
                search_path: environment.search_path().await,
                variables: environment.variables().await,
            },
            // No terminal service (tests): the app's own environment is all there is.
            None => ToolEnvironment {
                search_path: std::env::var_os("PATH"),
                variables: Vec::new(),
            },
        }
    }

    /// Swap settings at a turn boundary. An already running formatter finishes
    /// with its own snapshot; its probe results cannot pollute the new cache.
    pub(super) fn replace(&self, config: FormatterConfig) {
        let mut current = lock(&self.current);
        if current.config != config {
            *current = Arc::new(Settings {
                config,
                resolved: Mutex::new(HashMap::new()),
            });
        }
    }

    pub(super) fn enabled(&self) -> bool {
        lock(&self.current).config.enabled
    }

    pub(super) async fn format(&self, root: &Path, relative: &str) -> bool {
        let settings = Arc::clone(&lock(&self.current));
        let candidates = {
            let file_name = relative.rsplit('/').next().unwrap_or(relative);
            formatters_for(&settings.config, file_name)
        };
        if candidates.is_empty() {
            return false;
        }
        let tools = self.tool_environment().await;
        settings.format(root, relative, candidates, &tools).await
    }
}

impl Settings {
    /// Formats `relative` (under `root`) with the first applicable formatter. Returns
    /// whether one ran successfully, so the caller re-reads the file.
    async fn format(
        &self,
        root: &Path,
        relative: &str,
        candidates: Vec<Formatter>,
        tools: &ToolEnvironment,
    ) -> bool {
        let absolute = root.join(relative);
        for formatter in candidates {
            let resolved = self
                .resolve(&formatter, root, &absolute, tools.search_path.as_ref())
                .await;
            let Resolved::Available { program } = resolved else {
                continue;
            };
            let command = command_line(&formatter, program.as_deref(), &absolute.to_string_lossy());
            match run(root, &command, &formatter, &tools.variables).await {
                Ok(true) => return true,
                Ok(false) => {
                    tracing::warn!(formatter = %formatter.name, file = %relative, "formatter exited unsuccessfully");
                }
                Err(message) => {
                    tracing::warn!(formatter = %formatter.name, file = %relative, %message, "formatter did not run");
                }
            }
        }
        false
    }

    async fn resolve(
        &self,
        formatter: &Formatter,
        root: &Path,
        file: &Path,
        search_path: Option<&OsString>,
    ) -> Resolved {
        if let Some(found) = lock(&self.resolved).get(&formatter.name) {
            return found.clone();
        }
        let resolved = match &formatter.detection {
            None => Resolved::Available { program: None },
            Some(detection) => {
                probe(
                    detection.clone(),
                    root.to_path_buf(),
                    file.to_path_buf(),
                    search_path.cloned(),
                )
                .await
            }
        };
        lock(&self.resolved).insert(formatter.name.clone(), resolved.clone());
        resolved
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Finds out whether a built-in formatter applies, reading only small marker files
/// between the edited file's folder and the project root.
async fn probe(
    detection: Detection,
    root: PathBuf,
    file: PathBuf,
    search_path: Option<OsString>,
) -> Resolved {
    let start = file
        .parent()
        .map_or_else(|| root.clone(), Path::to_path_buf);
    let available = |program: Option<String>| Resolved::Available { program };
    match detection {
        Detection::OnPath(program) => match find_tool(program, search_path).await {
            Some(found) => available(Some(found)),
            None => Resolved::Unavailable,
        },
        Detection::MarkerAndPath { markers, program } => {
            let found = tokio::task::spawn_blocking(move || find_up(&start, &root, markers))
                .await
                .unwrap_or_default();
            match (found.is_empty(), find_tool(program, search_path).await) {
                (false, Some(found)) => available(Some(found)),
                _ => Resolved::Unavailable,
            }
        }
        Detection::NodeDependency { dependency, binary } => {
            tokio::task::spawn_blocking(move || {
                for manifest in find_up(&start, &root, &["package.json"]) {
                    if !declares_node_dependency(&manifest, dependency) {
                        continue;
                    }
                    let Some(dir) = manifest.parent() else {
                        continue;
                    };
                    if let Some(bin) = node_binary(dir, &root, binary) {
                        return available(Some(bin.to_string_lossy().into_owned()));
                    }
                }
                Resolved::Unavailable
            })
            .await
            .unwrap_or(Resolved::Unavailable)
        }
        Detection::ComposerDependency { package } => tokio::task::spawn_blocking(move || {
            let requires = find_up(&start, &root, &["composer.json"])
                .iter()
                .any(|manifest| declares_composer_package(manifest, package));
            if requires {
                available(None)
            } else {
                Resolved::Unavailable
            }
        })
        .await
        .unwrap_or(Resolved::Unavailable),
        Detection::Ruff => {
            let Some(bin) = find_tool("ruff", search_path).await else {
                return Resolved::Unavailable;
            };
            tokio::task::spawn_blocking(move || {
                for config in ["pyproject.toml", "ruff.toml", ".ruff.toml"] {
                    let Some(found) = find_up(&start, &root, &[config]).into_iter().next() else {
                        continue;
                    };
                    if config != "pyproject.toml" || small_text(&found).contains("[tool.ruff]") {
                        return available(Some(bin.clone()));
                    }
                }
                for dependency in ["requirements.txt", "pyproject.toml", "Pipfile"] {
                    let Some(found) = find_up(&start, &root, &[dependency]).into_iter().next()
                    else {
                        continue;
                    };
                    if small_text(&found).contains("ruff") {
                        return available(Some(bin.clone()));
                    }
                }
                Resolved::Unavailable
            })
            .await
            .unwrap_or(Resolved::Unavailable)
        }
        Detection::HelpProbe {
            program,
            args,
            expects,
        } => {
            let Some(bin) = find_tool(program, search_path).await else {
                return Resolved::Unavailable;
            };
            let output = tokio::time::timeout(
                PROBE_TIMEOUT,
                tokio::process::Command::new(&bin)
                    .args(args)
                    .current_dir(&root)
                    .stdin(std::process::Stdio::null())
                    .kill_on_drop(true)
                    .output(),
            )
            .await;
            match output {
                Ok(Ok(output)) if output.status.success() => {
                    let first = String::from_utf8_lossy(&output.stdout);
                    let first = first.lines().next().unwrap_or_default();
                    if expects.iter().all(|word| first.contains(word)) {
                        available(Some(bin))
                    } else {
                        Resolved::Unavailable
                    }
                }
                _ => Resolved::Unavailable,
            }
        }
    }
}

/// Runs the formatter with no terminal and no output capture, as `OpenCode` does.
/// `Ok(true)` when it exited successfully.
async fn run(
    root: &Path,
    command: &[String],
    formatter: &Formatter,
    variables: &[(OsString, OsString)],
) -> Result<bool, String> {
    let (program, args) = command
        .split_first()
        .ok_or("The formatter has no command.")?;
    let mut child = tokio::process::Command::new(program);
    child
        .args(args)
        .current_dir(root)
        .envs(variables.iter().map(|(name, value)| (name, value)))
        .envs(formatter.environment.iter())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    crate::terminal::own_process_group(&mut child);
    let mut child = child
        .spawn()
        .map_err(|error| format!("Could not start {program}: {error}"))?;
    let _group = crate::terminal::GroupGuard::new(child.id());
    match tokio::time::timeout(FORMAT_TIMEOUT, child.wait()).await {
        Ok(Ok(status)) => Ok(status.success()),
        Ok(Err(error)) => Err(error.to_string()),
        Err(_) => Err(format!(
            "{program} took longer than {} seconds and was stopped.",
            FORMAT_TIMEOUT.as_secs()
        )),
    }
}

/// Looks `program` up on `search_path` off the async workers (it stats files).
async fn find_tool(program: &str, search_path: Option<OsString>) -> Option<String> {
    let program = program.to_owned();
    tokio::task::spawn_blocking(move || which(&program, search_path.as_deref()))
        .await
        .ok()
        .flatten()
}

/// The first executable named `program` in the folders of `search_path`.
fn which(program: &str, search_path: Option<&OsStr>) -> Option<String> {
    std::env::split_paths(search_path?)
        .map(|dir| dir.join(program))
        .find(|candidate| is_executable(candidate))
        .map(|found| found.to_string_lossy().into_owned())
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    if std::fs::metadata(path).is_ok_and(|m| m.is_file()) {
        return true;
    }
    ["exe", "cmd", "bat"]
        .iter()
        .any(|ext| std::fs::metadata(path.with_extension(ext)).is_ok_and(|m| m.is_file()))
}

/// Existing files named one of `names`, from `start` up to and including `stop`,
/// nearest first.
fn find_up(start: &Path, stop: &Path, names: &[&str]) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut dir = Some(start);
    while let Some(current) = dir {
        for name in names {
            let candidate = current.join(name);
            if candidate.is_file() {
                found.push(candidate);
            }
        }
        if current == stop {
            break;
        }
        dir = current.parent();
    }
    found
}

/// `node_modules/.bin/<binary>` for `dir` or an ancestor up to the project root.
fn node_binary(dir: &Path, root: &Path, binary: &str) -> Option<PathBuf> {
    let mut current = Some(dir);
    while let Some(folder) = current {
        let candidate = folder.join("node_modules").join(".bin").join(binary);
        if is_executable(&candidate) {
            return Some(candidate);
        }
        if folder == root {
            break;
        }
        current = folder.parent();
    }
    None
}

fn small_text(path: &Path) -> String {
    let small = std::fs::metadata(path).is_ok_and(|m| m.len() <= MAX_MARKER_BYTES);
    if !small {
        return String::new();
    }
    std::fs::read_to_string(path).unwrap_or_default()
}

fn declares_node_dependency(manifest: &Path, dependency: &str) -> bool {
    let Ok(json) = serde_json::from_str::<serde_json::Value>(&small_text(manifest)) else {
        return false;
    };
    [
        "dependencies",
        "devDependencies",
        "peerDependencies",
        "optionalDependencies",
    ]
    .iter()
    .any(|key| {
        json.get(key)
            .and_then(|deps| deps.get(dependency))
            .is_some()
    })
}

fn declares_composer_package(manifest: &Path, package: &str) -> bool {
    let Ok(json) = serde_json::from_str::<serde_json::Value>(&small_text(manifest)) else {
        return false;
    };
    ["require", "require-dev"]
        .iter()
        .any(|key| json.get(key).and_then(|deps| deps.get(package)).is_some())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use sovra_core::code::{FormatterConfig, FormatterOverride};

    use super::{Formatters, declares_node_dependency, find_up, node_binary};

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sovra-fmt-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src/deep")).unwrap();
        dir
    }

    #[test]
    fn markers_are_found_up_to_the_project_root_nearest_first() {
        let root = temp("markers");
        std::fs::write(root.join(".clang-format"), "BasedOnStyle: LLVM").unwrap();
        std::fs::write(root.join("src/.clang-format"), "BasedOnStyle: Google").unwrap();
        let found = find_up(&root.join("src/deep"), &root, &[".clang-format"]);
        assert_eq!(
            found,
            [root.join("src/.clang-format"), root.join(".clang-format")]
        );
        // Nothing above the root is consulted.
        assert_eq!(
            find_up(&root.join("src"), &root.join("src"), &["Cargo.toml"]),
            Vec::<PathBuf>::new()
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn node_dependencies_and_binaries_are_read_from_the_nearest_package() {
        let root = temp("node");
        std::fs::write(
            root.join("package.json"),
            r#"{"devDependencies":{"prettier":"^3"}}"#,
        )
        .unwrap();
        assert!(declares_node_dependency(
            &root.join("package.json"),
            "prettier"
        ));
        assert!(!declares_node_dependency(
            &root.join("package.json"),
            "biome"
        ));
        assert_eq!(node_binary(&root.join("src"), &root, "prettier"), None);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let bin = root.join("node_modules/.bin");
            std::fs::create_dir_all(&bin).unwrap();
            std::fs::write(bin.join("prettier"), "#!/bin/sh\n").unwrap();
            std::fs::set_permissions(bin.join("prettier"), std::fs::Permissions::from_mode(0o755))
                .unwrap();
            assert_eq!(
                node_binary(&root.join("src/deep"), &root, "prettier"),
                Some(bin.join("prettier"))
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn a_configured_command_runs_in_the_project_and_failures_leave_the_file() {
        let root = temp("configured");
        std::fs::write(root.join("src/a.txt"), "x").unwrap();
        let mut config = FormatterConfig {
            enabled: true,
            overrides: std::collections::BTreeMap::default(),
        };
        #[cfg(unix)]
        let command = vec![
            "sh".to_owned(),
            "-c".to_owned(),
            "printf formatted > \"$0\"".to_owned(),
            "$FILE".to_owned(),
        ];
        #[cfg(not(unix))]
        let command = vec![
            "cmd".to_owned(),
            "/c".to_owned(),
            "echo formatted> $FILE".to_owned(),
        ];
        config.overrides.insert(
            "touch-txt".into(),
            FormatterOverride {
                command: Some(command),
                extensions: Some(vec![".txt".into()]),
                ..Default::default()
            },
        );
        config.overrides.insert(
            "broken".into(),
            FormatterOverride {
                command: Some(vec!["sovra-no-such-formatter".into(), "$FILE".into()]),
                extensions: Some(vec![".md".into()]),
                ..Default::default()
            },
        );
        let formatters = Formatters::new(config.clone());
        assert!(formatters.format(&root, "src/a.txt").await);
        assert_eq!(
            std::fs::read_to_string(root.join("src/a.txt"))
                .unwrap()
                .trim(),
            "formatted"
        );
        std::fs::write(root.join("notes.md"), "keep").unwrap();
        assert!(!formatters.format(&root, "notes.md").await);
        assert_eq!(
            std::fs::read_to_string(root.join("notes.md")).unwrap(),
            "keep"
        );
        assert!(
            !formatters.format(&root, "data.bin").await,
            "no formatter for .bin"
        );
        // Tools are looked up where the caller says, not on the app's own PATH.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let bin = root.join("login-bin");
            std::fs::create_dir_all(&bin).unwrap();
            let tool = bin.join("sovra-only-on-the-login-path");
            std::fs::write(&tool, "#!/bin/sh\n").unwrap();
            std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
            let login_path =
                std::env::join_paths([std::path::Path::new("/definitely/missing"), &bin]).unwrap();
            assert_eq!(
                super::find_tool("sovra-only-on-the-login-path", Some(login_path)).await,
                Some(tool.to_string_lossy().into_owned())
            );
            assert_eq!(
                super::find_tool("sovra-only-on-the-login-path", std::env::var_os("PATH")).await,
                None
            );
            assert_eq!(
                super::find_tool("sovra-only-on-the-login-path", None).await,
                None
            );
        }
        let off = Formatters::new(FormatterConfig::default());
        assert!(!off.format(&root, "src/a.txt").await);
        formatters.replace(FormatterConfig::default());
        std::fs::write(root.join("src/a.txt"), "unformatted").unwrap();
        assert!(!formatters.enabled());
        assert!(!formatters.format(&root, "src/a.txt").await);
        assert_eq!(
            std::fs::read_to_string(root.join("src/a.txt")).unwrap(),
            "unformatted"
        );
        formatters.replace(config);
        assert!(formatters.enabled());
        assert!(formatters.format(&root, "src/a.txt").await);
        let _ = std::fs::remove_dir_all(&root);
    }
}
