//! Start the program a local service runs inside, when the person already asked
//! for that service. Docker is the first such program. A missing program is not
//! installed here: installing still asks. An installed program is started
//! without a second question.

use std::path::Path;
use std::time::Duration;

use sovra_core::plugins::{HostProbe, ServiceProbe, classify_host};
use tokio::process::Command;
use tokio::time::{Instant, sleep, timeout};

const PROBE_FOR: Duration = Duration::from_secs(5);
const START_FOR: Duration = Duration::from_secs(30);

/// What the operating system says about a named host. An unknown name is
/// missing: Sovra does not start a program it does not know.
pub(crate) async fn probe_host(name: &str) -> HostProbe {
    if name != "Docker" {
        return HostProbe::Missing;
    }
    let answers = command_ok("docker", &["info"]).await;
    let binary = command_ok("docker", &["--version"]).await;
    classify_host(binary, answers, docker_app_present())
}

/// Start an installed Docker. Returns whether `docker info` then succeeds.
/// Does not install anything.
pub(crate) async fn start_host(name: &str) -> bool {
    if name != "Docker" {
        return false;
    }
    if !launch_docker().await {
        return false;
    }
    let deadline = Instant::now() + START_FOR;
    loop {
        if command_ok("docker", &["info"]).await {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        sleep(Duration::from_millis(500)).await;
    }
}

/// Whether `address` answered. Any HTTP status counts: the service is there.
/// A refused connection does not.
pub(crate) async fn probe_service(http: &reqwest::Client, address: &str) -> ServiceProbe {
    match timeout(Duration::from_secs(2), http.get(address).send()).await {
        Ok(Ok(_)) => ServiceProbe::Answering,
        _ => ServiceProbe::Silent,
    }
}

async fn command_ok(program: &str, args: &[&str]) -> bool {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    command.creation_flags(0x0800_0000);
    matches!(
        timeout(PROBE_FOR, command.status()).await,
        Ok(Ok(status)) if status.success()
    )
}

fn docker_app_present() -> bool {
    #[cfg(target_os = "macos")]
    {
        app_bundle("OrbStack") || app_bundle("Docker")
    }
    #[cfg(target_os = "windows")]
    {
        Path::new(r"C:\Program Files\Docker\Docker\Docker Desktop.exe").exists()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        false
    }
}

#[cfg(target_os = "macos")]
fn app_bundle(name: &str) -> bool {
    let mut paths = vec![format!("/Applications/{name}.app")];
    if let Some(home) = std::env::var_os("HOME") {
        paths.push(format!(
            "{}/Applications/{name}.app",
            Path::new(&home).display()
        ));
    }
    paths.iter().any(|path| Path::new(path).is_dir())
}

async fn launch_docker() -> bool {
    #[cfg(target_os = "macos")]
    {
        let app = if app_bundle("OrbStack") {
            "OrbStack"
        } else if app_bundle("Docker") {
            "Docker"
        } else {
            return false;
        };
        return command_ok("open", &["-a", app]).await;
    }
    #[cfg(target_os = "windows")]
    {
        return command_ok("cmd", &["/C", "start", "", "Docker Desktop"]).await;
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        // No password prompt: if this needs the person, it fails and the card
        // keeps the one Start button.
        command_ok("systemctl", &["--user", "start", "docker"]).await
    }
}
