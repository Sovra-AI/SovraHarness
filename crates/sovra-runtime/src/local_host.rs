//! Start the program a local service runs inside, when the person already asked
//! for that service. Docker is the first such program. A missing program is not
//! installed here: installing still asks. An installed program is started
//! without a second question.
//!
//! Desktop launchers often leave Homebrew and the app's own tools off `PATH`,
//! so Docker is looked up in the same kind of places as Ollama, not only by name.

mod supabase;

use std::path::{Path, PathBuf};
use std::time::Duration;

use sovra_core::plugins::{HostProbe, LocalHost, ServiceProbe, classify_host};
use tokio::process::Command;
use tokio::time::{sleep, timeout};

const PROBE_FOR: Duration = Duration::from_secs(5);
const START_FOR: Duration = Duration::from_secs(30);
/// How often to ask the service again after its host is up. One miss is not
/// the end: the database comes up after Docker, not in the same instant.
pub(crate) const SERVICE_PAUSE: Duration = Duration::from_millis(500);
pub(crate) const SERVICE_ATTEMPTS: usize = 60;

/// Places to find the `docker` command. A bare `docker` is tried first, then
/// the directories a desktop `PATH` (`/usr/bin:/bin:/usr/sbin:/sbin`) omits.
pub(crate) fn docker_programs(home: Option<&Path>) -> Vec<PathBuf> {
    let mut programs = vec![PathBuf::from("docker")];
    if let Some(home) = home {
        programs.push(home.join(".local/bin/docker"));
        programs.push(home.join(".docker/bin/docker"));
    }
    #[cfg(target_os = "macos")]
    programs.extend(
        [
            "/opt/homebrew/bin/docker",
            "/usr/local/bin/docker",
            "/Applications/Docker.app/Contents/Resources/bin/docker",
        ]
        .map(PathBuf::from),
    );
    #[cfg(windows)]
    programs.push(PathBuf::from(
        r"C:\Program Files\Docker\Docker\resources\bin\docker.exe",
    ));
    programs
}

/// What those candidate programs mean. `exists` and `info_ok` are injected in
/// tests; the real check uses the file system and `docker info`.
pub(crate) fn probe_from_programs(
    programs: &[PathBuf],
    exists: impl Fn(&Path) -> bool,
    info_ok: impl Fn(&Path) -> bool,
    can_launch: bool,
) -> HostProbe {
    let binary = programs.iter().any(|path| exists(path));
    let answers = programs.iter().any(|path| exists(path) && info_ok(path));
    classify_host(binary, answers, can_launch)
}

/// What the operating system says about a named host. An unknown name is
/// missing: Sovra does not start a program it does not know.
pub(crate) async fn probe_host(name: &str, home: Option<&Path>) -> HostProbe {
    if name != "Docker" {
        return HostProbe::Missing;
    }
    let programs = docker_programs(home);
    let mut found = Vec::with_capacity(programs.len());
    let mut info = Vec::with_capacity(programs.len());
    for program in &programs {
        let present = program_present(program).await;
        found.push(present);
        info.push(present && command_ok(program, &["info"]).await);
    }
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    let can_launch = docker_app_present(home).await;
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let can_launch = false;
    probe_from_programs(
        &programs,
        |path| {
            programs
                .iter()
                .zip(&found)
                .any(|(candidate, present)| candidate == path && *present)
        },
        |path| {
            programs
                .iter()
                .zip(&info)
                .any(|(candidate, answers)| candidate == path && *answers)
        },
        can_launch,
    )
}

/// Start an installed Docker. Returns whether `docker info` then succeeds
/// through one of [`docker_programs`], not only a `docker` on `PATH`.
/// Does not install anything.
pub(crate) async fn start_host(name: &str, home: Option<&Path>) -> bool {
    if name != "Docker" {
        return false;
    }
    // Bound the whole attempt, including launch and every candidate probe.
    // Checking a deadline only between sweeps lets a slow sweep overrun it.
    timeout(START_FOR, async {
        if !launch_docker(home).await {
            return false;
        }
        loop {
            if matches!(probe_host(name, home).await, HostProbe::Running) {
                return true;
            }
            sleep(SERVICE_PAUSE).await;
        }
    })
    .await
    .unwrap_or(false)
}

/// Runs inside an owned connection task; dropping the task cancels probes and
/// stops their child processes. The home folder comes from app configuration.
pub(crate) async fn prepare(
    http: &reqwest::Client,
    host: LocalHost,
    address: &str,
    intent: sovra_core::plugins::StartIntent,
    home: Option<&Path>,
    service_root: Option<&Path>,
) -> Result<(HostProbe, ServiceProbe), String> {
    use sovra_core::plugins::{HostBringUp, bring_up};
    let mut probe = probe_host(host.name, home).await;
    match bring_up(&host, true, probe, intent) {
        HostBringUp::Leave | HostBringUp::Wait { .. } => return Ok((probe, ServiceProbe::Silent)),
        HostBringUp::Start => {
            tracing::info!(host = host.name, "starting local host");
            if !start_host(host.name, home).await {
                return Ok((
                    HostProbe::Stopped { can_start: false },
                    ServiceProbe::Silent,
                ));
            }
            probe = HostProbe::Running;
        }
        HostBringUp::CheckService => {}
    }
    if probe_service(http, address).await == ServiceProbe::Silent
        && address == "http://127.0.0.1:54321/mcp"
    {
        let root = service_root
            .ok_or("The local service folder is unavailable. Restart Sovra and retry.")?;
        supabase::start(&root.join("supabase"), home).await?;
    }
    Ok((probe, wait_for_service(http, address).await))
}

async fn wait_for_service(http: &reqwest::Client, address: &str) -> ServiceProbe {
    for attempt in 0..SERVICE_ATTEMPTS {
        let service = probe_service(http, address).await;
        if service == ServiceProbe::Answering {
            return service;
        }
        if attempt + 1 < SERVICE_ATTEMPTS {
            sleep(SERVICE_PAUSE).await;
        }
    }
    ServiceProbe::Silent
}

/// Whether `address` answered. Any HTTP status counts: the service is there.
/// A refused connection does not.
pub(crate) async fn probe_service(http: &reqwest::Client, address: &str) -> ServiceProbe {
    match timeout(Duration::from_secs(2), http.get(address).send()).await {
        Ok(Ok(_)) => ServiceProbe::Answering,
        _ => ServiceProbe::Silent,
    }
}

async fn program_present(path: &Path) -> bool {
    if path.components().count() > 1 {
        tokio::fs::metadata(path)
            .await
            .is_ok_and(|metadata| metadata.is_file())
    } else {
        command_ok(path, &["--version"]).await
    }
}

async fn command_ok(program: &Path, args: &[&str]) -> bool {
    command_ok_with_timeout(program, args, PROBE_FOR).await
}

async fn command_ok_with_timeout(program: &Path, args: &[&str], limit: Duration) -> bool {
    command_ok_in(program, args, None, limit).await
}

async fn command_ok_in(
    program: &Path,
    args: &[&str],
    directory: Option<&Path>,
    limit: Duration,
) -> bool {
    let mut command = Command::new(program);
    command
        .args(args)
        .kill_on_drop(true)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    if let Some(directory) = directory {
        command.current_dir(directory);
    }
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    matches!(
        timeout(limit, command.status()).await,
        Ok(Ok(status)) if status.success()
    )
}

#[cfg(target_os = "macos")]
async fn docker_app_present(home: Option<&Path>) -> bool {
    app_bundle("OrbStack", home).await || app_bundle("Docker", home).await
}

#[cfg(target_os = "windows")]
async fn docker_app_present(_home: Option<&Path>) -> bool {
    tokio::fs::metadata(r"C:\Program Files\Docker\Docker\Docker Desktop.exe")
        .await
        .is_ok_and(|metadata| metadata.is_file())
}

#[cfg(target_os = "macos")]
async fn app_bundle(name: &str, home: Option<&Path>) -> bool {
    let mut paths = vec![PathBuf::from(format!("/Applications/{name}.app"))];
    if let Some(home) = home {
        paths.push(home.join("Applications").join(format!("{name}.app")));
    }
    for path in paths {
        if tokio::fs::metadata(path)
            .await
            .is_ok_and(|metadata| metadata.is_dir())
        {
            return true;
        }
    }
    false
}

#[cfg(target_os = "macos")]
async fn launch_docker(home: Option<&Path>) -> bool {
    let app = if app_bundle("OrbStack", home).await {
        "OrbStack"
    } else if app_bundle("Docker", home).await {
        "Docker"
    } else {
        return false;
    };
    command_ok(Path::new("open"), &["-a", app]).await
}

#[cfg(target_os = "windows")]
async fn launch_docker(_home: Option<&Path>) -> bool {
    command_ok(
        Path::new("cmd"),
        &[
            "/C",
            "start",
            "",
            r"C:\Program Files\Docker\Docker\Docker Desktop.exe",
        ],
    )
    .await
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
async fn launch_docker(_home: Option<&Path>) -> bool {
    // No password prompt: if this needs the person, the card keeps its Start button.
    command_ok(Path::new("systemctl"), &["--user", "start", "docker"]).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use sovra_core::plugins::LocalStep;

    #[cfg(unix)]
    #[tokio::test]
    async fn a_timed_out_host_probe_stops_its_process() {
        let dir = tempfile::tempdir().expect("temporary probe directory");
        let pid_path = dir.path().join("probe.pid");
        let pid_arg = pid_path.to_str().expect("temporary path is UTF-8");
        let probe = command_ok_with_timeout(
            Path::new("sh"),
            &[
                "-c",
                "printf '%s' $$ > \"$1\"; exec sleep 30",
                "probe",
                pid_arg,
            ],
            Duration::from_secs(1),
        )
        .await;
        assert!(!probe, "a stalled probe must time out");
        let pid = tokio::fs::read_to_string(&pid_path)
            .await
            .expect("the probe started before timing out");
        timeout(Duration::from_secs(3), async {
            loop {
                let running = Command::new("kill")
                    .args(["-0", pid.trim()])
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status()
                    .await
                    .expect("probe process status");
                if !running.success() {
                    break;
                }
                sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the timed-out process is killed and reaped");
    }

    fn database() -> LocalHost {
        LocalHost {
            name: "Docker",
            runs: "the database on this computer",
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_binary_only_at_the_known_macos_paths_counts_as_installed() {
        let programs = docker_programs(None);
        let known = [
            "/opt/homebrew/bin/docker",
            "/usr/local/bin/docker",
            "/Applications/Docker.app/Contents/Resources/bin/docker",
        ];
        for only in known {
            assert!(
                programs.iter().any(|path| path == Path::new(only)),
                "{only} is not one of the lookup paths"
            );
            // The bare name is not present. Only this absolute path is.
            let probe =
                probe_from_programs(&programs, |path| path == Path::new(only), |_| false, false);
            assert!(
                matches!(probe, HostProbe::Stopped { .. }),
                "{only} was treated as missing: {probe:?}"
            );
            // `docker info` succeeding at that path is a running host, so the
            // card does not fall back to the Start Docker button.
            let running = probe_from_programs(
                &programs,
                |path| path == Path::new(only),
                |path| path == Path::new(only),
                false,
            );
            assert_eq!(running, HostProbe::Running, "{only}");
        }
    }

    #[tokio::test]
    async fn a_service_that_answers_on_a_later_probe_is_ready_without_another_click() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("local server");
        let address = format!("http://{}/", listener.local_addr().expect("local address"));
        let server = tokio::runtime::Handle::current().spawn(async move {
            // The first socket deliberately never replies, so the real probe
            // must time out and make another request before readiness changes.
            let (_silent, _) = listener.accept().await.expect("first probe");
            let (mut answering, _) = listener.accept().await.expect("later probe");
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                assert!(request.len() < 4096, "bounded local test request");
                request.push(answering.read_u8().await.expect("request header"));
            }
            answering
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await
                .expect("service answer");
            answering.shutdown().await.expect("finished response");
        });
        let result = timeout(
            Duration::from_secs(8),
            wait_for_service(&reqwest::Client::new(), &address),
        )
        .await;
        server.abort();
        let _ = server.await;
        let service = result.expect("a later answer completes without another command");
        let decision =
            sovra_core::plugins::local_readiness(&database(), HostProbe::Running, service);
        assert!(decision.ready);
        assert_eq!(decision.step, LocalStep::Ready);
    }
}
