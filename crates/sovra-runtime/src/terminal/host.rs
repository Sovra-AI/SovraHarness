//! Finding out what computer commands run on, once at start-up.

use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use sovra_core::terminal::{
    HostOs, HostSystem, ShellKind, choose_shell, os_release_name, windows_version_name,
};

use super::TerminalConfig;

/// System probes are tiny; anything slower is broken and must not delay start-up.
const PROBE_TIMEOUT: Duration = Duration::from_secs(2);
/// A login shell sourcing a heavy profile (nvm, conda) can take a few seconds.
const LOGIN_ENV_TIMEOUT: Duration = Duration::from_secs(10);
const ENV_MARKER: &str = "__SOVRA_LOGIN_ENV__";

pub(super) async fn detect(config: &TerminalConfig) -> HostSystem {
    let os = HostOs::current();
    let login_shell = config.login_shell.clone();
    let search_path = config.search_path.clone();
    let (shell, shell_path) = tokio::task::spawn_blocking(move || {
        choose_shell(os, login_shell.as_deref(), |name| {
            find_program(name, search_path.as_deref())
        })
    })
    .await
    .unwrap_or_else(|_| fallback_shell(os));
    let os_version = os_version(os)
        .await
        .unwrap_or_else(|| os.label().to_owned());
    HostSystem {
        os,
        os_version,
        arch: std::env::consts::ARCH.to_owned(),
        shell,
        shell_path,
        working_dir: config.working_dir.display().to_string(),
    }
}

fn fallback_shell(os: HostOs) -> (ShellKind, String) {
    match os {
        HostOs::Windows => (ShellKind::PowerShell, "powershell.exe".to_owned()),
        HostOs::Linux | HostOs::MacOs | HostOs::OtherUnix => (ShellKind::Sh, "/bin/sh".to_owned()),
    }
}

/// Looks `name` up on `PATH` (with `.exe` on Windows).
fn find_program(name: &str, search_path: Option<&OsStr>) -> Option<String> {
    let file = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_owned()
    };
    std::env::split_paths(search_path?)
        .map(|dir| dir.join(&file))
        .find(|candidate| candidate.is_file())
        .map(|found| found.display().to_string())
}

async fn probe(program: &str, args: &[&str]) -> Option<String> {
    let mut command = tokio::process::Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    super::process::hide_window(&mut command);
    let output = tokio::time::timeout(PROBE_TIMEOUT, command.output())
        .await
        .ok()?
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        .filter(|text| !text.is_empty())
}

async fn os_version(os: HostOs) -> Option<String> {
    match os {
        HostOs::Linux => {
            for path in ["/etc/os-release", "/usr/lib/os-release"] {
                if let Ok(text) = tokio::fs::read_to_string(path).await
                    && let Some(name) = os_release_name(&text)
                {
                    return Some(name);
                }
            }
            probe("uname", &["-sr"]).await
        }
        HostOs::MacOs => probe("sw_vers", &["-productVersion"])
            .await
            .map(|version| format!("macOS {version}")),
        HostOs::Windows => probe("cmd", &["/D", "/C", "ver"])
            .await
            .and_then(|text| windows_version_name(&text)),
        HostOs::OtherUnix => probe("uname", &["-sr"]).await,
    }
}

/// The environment a login shell would have. Apps started from a desktop launcher
/// miss `PATH` entries added in shell profiles (Homebrew, nvm, cargo), so commands
/// like `npm` would fail; editors such as VS Code resolve the same way. Empty on
/// Windows (GUI apps get the full environment there) or when the shell misbehaves.
///
/// An interactive shell wants the terminal for job control. When Sovra itself was
/// started from a terminal (a development launch), a shell in a background process
/// group stops itself waiting for it and the probe times out. So zsh is asked not
/// to do job control (`+m`), and bash, which has no such switch, is started in a
/// session of its own with no terminal: through `setsid` where the system has it
/// (Linux), else through the system's Perl (macOS has no `setsid` program).
pub(super) async fn login_environment(host: &HostSystem) -> Vec<(OsString, OsString)> {
    let new_session = match host.shell {
        ShellKind::Bash => new_session_program().await,
        ShellKind::Zsh | ShellKind::Sh | ShellKind::PowerShell => None,
    };
    probe_login_environment(host, new_session).await
}

/// A program that starts the shell in a session of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NewSession {
    Setsid(&'static str),
    Perl(&'static str),
}

/// Leaves the terminal's session, then becomes the program named after it.
const PERL_NEW_SESSION: &str = "use POSIX (); POSIX::setsid(); exec { $ARGV[0] } @ARGV; exit 127;";

async fn probe_login_environment(
    host: &HostSystem,
    new_session: Option<NewSession>,
) -> Vec<(OsString, OsString)> {
    let flags = login_flags(host.shell);
    if flags.is_empty() {
        return Vec::new();
    }
    // Either launcher makes the shell the leader of a new session and group
    // under the same process id, so the group can still be stopped by it. (It
    // must not be given a group of its own first: a group leader cannot start
    // a session.)
    let mut command = match new_session {
        Some(NewSession::Setsid(setsid)) => {
            let mut command = tokio::process::Command::new(setsid);
            command.arg(&host.shell_path);
            command
        }
        Some(NewSession::Perl(perl)) => {
            let mut command = tokio::process::Command::new(perl);
            command
                .args(["-e", PERL_NEW_SESSION, "--"])
                .arg(&host.shell_path);
            command
        }
        None => {
            let mut command = tokio::process::Command::new(&host.shell_path);
            super::process::own_group(&mut command);
            command
        }
    };
    command
        .args(flags)
        .arg(format!("printf '%s' {ENV_MARKER}; command env -0"))
        .current_dir(Path::new(&host.working_dir))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            tracing::warn!(%error, "could not read the login shell environment");
            return Vec::new();
        }
    };
    // On a timeout this stops the shell and everything its profile started.
    let group = super::process::GroupGuard::new(child.id());
    match tokio::time::timeout(LOGIN_ENV_TIMEOUT, child.wait_with_output()).await {
        Ok(Ok(output)) => {
            group.finished();
            let env = parse_login_env(&output.stdout);
            tracing::debug!(variables = env.len(), "resolved login shell environment");
            env
        }
        Ok(Err(error)) => {
            tracing::warn!(%error, "could not read the login shell environment");
            Vec::new()
        }
        Err(_) => {
            tracing::warn!("login shell environment timed out; using the app's own");
            Vec::new()
        }
    }
}

/// How each shell is asked for its login environment; empty when it isn't.
fn login_flags(shell: ShellKind) -> &'static [&'static str] {
    match shell {
        ShellKind::Bash => &["-l", "-i", "-c"],
        // `+m`: interactive (so `.zshrc` is read) but without job control.
        ShellKind::Zsh => &["-l", "-i", "+m", "-c"],
        ShellKind::Sh => &["-l", "-c"],
        ShellKind::PowerShell => &[],
    }
}

/// The system's `setsid`, where there is one (Linux), else its Perl (macOS
/// has no `setsid` program but ships Perl). `None` leaves the shell in the
/// terminal's session, as before.
async fn new_session_program() -> Option<NewSession> {
    if !cfg!(unix) {
        return None;
    }
    for candidate in ["/usr/bin/setsid", "/bin/setsid"] {
        if tokio::fs::try_exists(candidate).await.unwrap_or(false) {
            return Some(NewSession::Setsid(candidate));
        }
    }
    let perl = "/usr/bin/perl";
    tokio::fs::try_exists(perl)
        .await
        .unwrap_or(false)
        .then_some(NewSession::Perl(perl))
}

/// Variables describing the probe shell itself, not the person's setup.
const SHELL_STATE: &[&str] = &["PWD", "OLDPWD", "SHLVL", "_", "PS1", "PS2", "TERM"];

fn parse_login_env(stdout: &[u8]) -> Vec<(OsString, OsString)> {
    let Some(start) = stdout
        .windows(ENV_MARKER.len())
        .position(|window| window == ENV_MARKER.as_bytes())
    else {
        return Vec::new();
    };
    stdout[start + ENV_MARKER.len()..]
        .split(|&byte| byte == 0)
        .filter_map(|entry| {
            let split = entry.iter().position(|&byte| byte == b'=')?;
            let (key, value) = (&entry[..split], &entry[split + 1..]);
            let key = std::str::from_utf8(key).ok()?;
            let valid = !key.is_empty()
                && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                && !SHELL_STATE.contains(&key);
            valid.then(|| (OsString::from(key), bytes_to_os(value)))
        })
        .collect()
}

#[cfg(unix)]
fn bytes_to_os(bytes: &[u8]) -> OsString {
    use std::os::unix::ffi::OsStringExt;
    OsString::from_vec(bytes.to_vec())
}

#[cfg(not(unix))]
fn bytes_to_os(bytes: &[u8]) -> OsString {
    OsString::from(String::from_utf8_lossy(bytes).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_env_is_read_after_the_marker_only() {
        let mut stdout = b"Welcome back! PATH=/fake\n".to_vec();
        stdout.extend_from_slice(ENV_MARKER.as_bytes());
        stdout.extend_from_slice(
            b"PATH=/opt/homebrew/bin:/usr/bin\0HOME=/Users/ada\0SHLVL=2\0MULTI=a\nb\0bad key=x\0\0",
        );
        let env = parse_login_env(&stdout);
        let keys: Vec<&str> = env.iter().filter_map(|(key, _)| key.to_str()).collect();
        assert_eq!(keys, ["PATH", "HOME", "MULTI"]);
        assert_eq!(env[0].1, OsString::from("/opt/homebrew/bin:/usr/bin"));
        assert_eq!(env[2].1, OsString::from("a\nb"));
        assert_eq!(parse_login_env(b"no marker"), []);
    }

    #[test]
    fn interactive_shells_are_asked_in_a_way_that_needs_no_terminal() {
        assert!(login_flags(ShellKind::Zsh).contains(&"+m"));
        assert_eq!(login_flags(ShellKind::Bash), ["-l", "-i", "-c"]);
        assert!(!login_flags(ShellKind::Sh).contains(&"-i"));
        assert_eq!(login_flags(ShellKind::PowerShell), [] as [&str; 0]);
    }

    /// The probe end to end, with a stand-in shell so nobody's profile is run.
    #[cfg(unix)]
    #[tokio::test]
    async fn the_probe_reads_what_the_shell_prints() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().expect("temp dir");
        let shell = dir.path().join("stand-in-shell");
        // Called as `shell -l -c <script>`: run the script, skip the profile.
        std::fs::write(
            &shell,
            "#!/bin/sh\nSOVRA_PROBE=seen exec /bin/sh -c \"$3\"\n",
        )
        .expect("shell");
        std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755)).expect("mode");
        let host = HostSystem {
            os: HostOs::current(),
            os_version: String::new(),
            arch: String::new(),
            shell: ShellKind::Sh,
            shell_path: shell.display().to_string(),
            working_dir: dir.path().display().to_string(),
        };
        let env = login_environment(&host).await;
        assert!(
            env.iter()
                .any(|(key, value)| key == "SOVRA_PROBE" && value == "seen"),
            "{env:?}"
        );
    }

    /// Where there is no `setsid` program (macOS), Perl starts the shell in a
    /// session of its own: the shell must then lead that session.
    #[cfg(unix)]
    #[tokio::test]
    async fn perl_starts_the_shell_in_a_session_of_its_own() {
        use std::os::unix::fs::PermissionsExt as _;
        let perl = "/usr/bin/perl";
        if !Path::new(perl).exists() {
            return;
        }
        let dir = tempfile::tempdir().expect("temp dir");
        let shell = dir.path().join("stand-in-shell");
        // `ps -o stat=` marks a session leader with `s`, on macOS and Linux
        // alike; macOS `ps` cannot show a session id to compare.
        std::fs::write(
            &shell,
            "#!/bin/sh\nSOVRA_STAT=$(ps -o stat= -p $$ | tr -d ' ') exec /bin/sh -c \"$3\"\n",
        )
        .expect("shell");
        std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755)).expect("mode");
        let host = HostSystem {
            os: HostOs::current(),
            os_version: String::new(),
            arch: String::new(),
            shell: ShellKind::Sh,
            shell_path: shell.display().to_string(),
            working_dir: dir.path().display().to_string(),
        };
        let value = |env: &[(OsString, OsString)], name: &str| {
            env.iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.to_string_lossy().into_owned())
        };
        let leads = |env: &[(OsString, OsString)]| {
            let stat = value(env, "SOVRA_STAT").expect("the shell's state");
            stat.contains('s')
        };
        let env = probe_login_environment(&host, Some(NewSession::Perl(perl))).await;
        assert!(leads(&env), "the shell leads a session of its own: {env:?}");
        // Without a launcher the shell stays in the session it was started from.
        let env = probe_login_environment(&host, None).await;
        assert!(!leads(&env), "{env:?}");
    }

    #[test]
    fn programs_are_found_on_the_search_path() {
        let dir = std::env::temp_dir().join(format!("sovra-find-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let name = if cfg!(windows) { "tool.exe" } else { "tool" };
        std::fs::write(dir.join(name), b"").expect("fake program");
        let path = std::env::join_paths([Path::new("/definitely/missing"), &dir]).expect("path");
        let found = find_program("tool", Some(&path)).expect("found");
        assert!(found.ends_with(name));
        assert_eq!(find_program("absent", Some(&path)), None);
        assert_eq!(find_program("tool", None), None);
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[tokio::test]
    async fn detection_describes_this_computer() {
        let config = TerminalConfig {
            settings_path: std::env::temp_dir().join("unused.json"),
            working_dir: std::env::temp_dir(),
            login_shell: None,
            search_path: std::env::var_os("PATH"),
            use_login_env: false,
        };
        let host = detect(&config).await;
        assert_eq!(host.os, HostOs::current());
        assert_eq!(host.arch, std::env::consts::ARCH);
        assert_ne!(host.os_version, "");
        assert_ne!(host.shell_path, "");
    }
}
