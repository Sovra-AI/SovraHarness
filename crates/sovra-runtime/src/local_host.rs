//! Start the program a local service runs inside, when the person already asked
//! for that service. Docker is the first such program. A missing program is not
//! installed here: installing still asks. An installed program is started
//! without a second question.
//!
//! Desktop launchers often leave Homebrew and the app's own tools off `PATH`,
//! so Docker is looked up in the same kind of places as Ollama, not only by name.

use std::path::{Path, PathBuf};
use std::time::Duration;

use sovra_core::plugins::{
    HostProbe, LocalHost, LocalReadiness, ServiceProbe, classify_host, local_readiness,
};
use tokio::process::Command;
use tokio::time::{Instant, sleep, timeout};

const PROBE_FOR: Duration = Duration::from_secs(5);
const START_FOR: Duration = Duration::from_secs(30);
/// How often to ask the service again after its host is up. One miss is not
/// the end: the database comes up after Docker, not in the same instant.
pub(crate) const SERVICE_PAUSE: Duration = Duration::from_millis(500);
pub(crate) const SERVICE_ATTEMPTS: usize = 60;

/// Places to find the `docker` command. A bare `docker` is tried first, then
/// the directories a desktop `PATH` (`/usr/bin:/bin:/usr/sbin:/sbin`) omits.
pub(crate) fn docker_programs() -> Vec<PathBuf> {
    let mut programs = vec![PathBuf::from("docker")];
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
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

/// Fold a series of service answers into one. Answering stops the wait. A
/// silent answer before [`SERVICE_ATTEMPTS`] does not: the caller asks again.
pub(crate) fn fold_service_wait(script: &[ServiceProbe]) -> ServiceProbe {
    let mut last = ServiceProbe::Silent;
    for (attempt, latest) in script.iter().copied().enumerate().take(SERVICE_ATTEMPTS) {
        last = latest;
        if latest == ServiceProbe::Answering {
            return ServiceProbe::Answering;
        }
        if attempt + 1 >= SERVICE_ATTEMPTS {
            return ServiceProbe::Silent;
        }
    }
    last
}

/// True while another probe is still owed. One silent answer is not enough to stop.
pub(crate) fn still_waiting(script: &[ServiceProbe]) -> bool {
    !matches!(script.last(), Some(ServiceProbe::Answering)) && script.len() < SERVICE_ATTEMPTS
}

/// The readiness decision after the host probe and every service answer so far.
/// When this is ready, the connection continues. There is no second button.
pub(crate) fn outcome_after_host(
    host: &LocalHost,
    host_probe: HostProbe,
    service_script: &[ServiceProbe],
) -> LocalReadiness {
    let service = if matches!(host_probe, HostProbe::Running) {
        fold_service_wait(service_script)
    } else {
        ServiceProbe::Silent
    };
    local_readiness(host, host_probe, service)
}

/// What the operating system says about a named host. An unknown name is
/// missing: Sovra does not start a program it does not know.
pub(crate) async fn probe_host(name: &str) -> HostProbe {
    if name != "Docker" {
        return HostProbe::Missing;
    }
    let programs = docker_programs();
    let mut found = Vec::with_capacity(programs.len());
    let mut info = Vec::with_capacity(programs.len());
    for program in &programs {
        let present = program_present(program).await;
        found.push(present);
        info.push(present && command_ok(program, &["info"]).await);
    }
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
        docker_app_present(),
    )
}

/// Start an installed Docker. Returns whether `docker info` then succeeds
/// through one of [`docker_programs`], not only a `docker` on `PATH`.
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
        if matches!(probe_host(name).await, HostProbe::Running) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        sleep(SERVICE_PAUSE).await;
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

async fn program_present(path: &Path) -> bool {
    if path.components().count() > 1 {
        path.is_file()
    } else {
        command_ok(path, &["--version"]).await
    }
}

async fn command_ok(program: &Path, args: &[&str]) -> bool {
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
        return command_ok(Path::new("open"), &["-a", app]).await;
    }
    #[cfg(target_os = "windows")]
    {
        return command_ok(Path::new("cmd"), &["/C", "start", "", "Docker Desktop"]).await;
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        // No password prompt: if this needs the person, it fails and the card
        // keeps the one Start button.
        command_ok(Path::new("systemctl"), &["--user", "start", "docker"]).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sovra_core::plugins::LocalStep;

    fn database() -> LocalHost {
        LocalHost {
            name: "Docker",
            runs: "the database on this computer",
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_binary_only_at_the_known_macos_paths_counts_as_installed() {
        let programs = docker_programs();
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

    #[test]
    fn a_service_that_answers_on_a_later_probe_is_ready_without_another_click() {
        let host = database();
        let one_miss = [ServiceProbe::Silent];
        assert!(
            still_waiting(&one_miss),
            "one silent probe must not end the wait"
        );
        assert!(!outcome_after_host(&host, HostProbe::Running, &one_miss).ready);

        let later = [
            ServiceProbe::Silent,
            ServiceProbe::Silent,
            ServiceProbe::Answering,
        ];
        assert!(!still_waiting(&later));
        let decision = outcome_after_host(&host, HostProbe::Running, &later);
        assert!(decision.ready);
        assert_eq!(decision.step, LocalStep::Ready);
    }
}
