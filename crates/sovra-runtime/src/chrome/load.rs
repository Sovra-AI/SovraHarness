//! Loads the staged helper into Sovra's own Chrome profile.
//!
//! Chrome's `Extensions.loadUnpacked` adds the helper to that one process. Chrome
//! forgets it when the process quits, so every launch loads it again: a window
//! opened any other way has no helper and can only sit on a blank page. The
//! process stays open because it is the window Sovra drives. The daily Chrome
//! profile is never used.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

use super::ChromePaths;

const FORBIDDEN: &[&str] = &[
    "--enable-automation",
    "--enable-unsafe-extension-debugging",
    "--load-extension",
];

/// Arguments for the one Chrome process that loads the helper.
pub(crate) fn launch_arguments(profile: &Path, port: u16) -> Vec<String> {
    vec![
        format!("--user-data-dir={}", profile.display()),
        "--no-first-run".to_owned(),
        "--no-default-browser-check".to_owned(),
        "--disable-sync".to_owned(),
        format!("--remote-debugging-port={port}"),
        format!("--remote-allow-origins=http://127.0.0.1:{port}"),
        "--window-position=40,40".to_owned(),
        "--window-size=1200,820".to_owned(),
        "--new-window".to_owned(),
        "about:blank".to_owned(),
    ]
}

pub(crate) fn forbidden_flag(args: &[String]) -> Option<&'static str> {
    args.iter()
        .find_map(|arg| FORBIDDEN.iter().copied().find(|flag| arg.contains(flag)))
}

/// The helper loads only into a Sovra profile, never the daily Chrome folder.
pub(crate) fn profile_allowed(path: &Path) -> bool {
    let text = path.to_string_lossy();
    let owned =
        text.contains("SovraHarness") || text.contains("/sovra/") || text.contains("\\sovra\\");
    let daily = text.contains("Google/Chrome")
        || text.contains("Google\\Chrome")
        || text.contains("google-chrome");
    owned && !daily
}

/// A window Sovra opened with the helper is up for this profile. A window
/// without the launch port never had the helper and does not count.
pub(crate) fn window_open(profile: &Path) -> bool {
    #[cfg(unix)]
    {
        unix::helper_running(profile)
    }
    #[cfg(not(unix))]
    {
        let _ = profile;
        false
    }
}

/// Closes only the Sovra profile window. The daily Chrome profile is ignored.
pub(crate) fn close_window(profile: &Path) {
    #[cfg(unix)]
    {
        unix::quit_profile(profile);
    }
    #[cfg(not(unix))]
    {
        let _ = profile;
    }
}

pub(crate) fn load_helper(paths: &ChromePaths) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        unix::load(paths)
    }
    #[cfg(not(unix))]
    {
        let _ = paths;
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "this computer loads the Chrome helper with its own tools",
        ))
    }
}

#[cfg(unix)]
mod unix {
    use super::{
        ChromePaths, Duration, Instant, Path, Read, SocketAddr, Stdio, TcpStream, Write,
        forbidden_flag, launch_arguments, profile_allowed,
    };
    use std::path::PathBuf;
    use std::process::Command;

    pub(super) fn load(paths: &ChromePaths) -> std::io::Result<()> {
        if !paths.chrome_binary.is_file() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "Google Chrome is not on this computer",
            ));
        }
        if !profile_allowed(&paths.config_dir) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "the Chrome helper only loads in Sovra's own profile",
            ));
        }
        let extension = paths.stage_dir.join("extension");
        if !extension.join("manifest.json").is_file() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "the Chrome helper folder is not ready",
            ));
        }
        let _guard = launch_lock();
        std::fs::create_dir_all(&paths.config_dir)?;
        std::fs::create_dir_all(&paths.stage_dir)?;
        // The path in the launch argument has to be the one later process
        // scans look for.
        let profile = paths
            .config_dir
            .canonicalize()
            .unwrap_or_else(|_| paths.config_dir.clone());
        // Chrome hands a second launch to the process already using the profile,
        // which would ignore the port and never get the helper.
        quit_profile(&profile);
        let port = free_port()?;
        let args = launch_arguments(&profile, port);
        if let Some(flag) = forbidden_flag(&args) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("refusing to launch Chrome with {flag}"),
            ));
        }
        super::super::record_launch_args(&paths.stage_dir, &args)?;
        let mut command = Command::new(&paths.chrome_binary);
        command
            .args(&args)
            // Belongs to Sovra's own window. Chrome on X11 stops following
            // window resizes when it inherits one.
            .env_remove("DESKTOP_STARTUP_ID")
            .env_remove("XDG_ACTIVATION_TOKEN")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        {
            use std::os::unix::process::CommandExt as _;
            command.process_group(0);
        }
        let child = command.spawn()?;
        let mut stop = StopChrome {
            profile,
            child: Some(child),
            keep: false,
        };
        let loaded = (|| {
            super::super::record_contact(&paths.stage_dir, "127.0.0.1")?;
            let socket_url = browser_socket(port)?;
            let mut socket = connect_socket(&socket_url)?;
            let extension = extension.canonicalize().unwrap_or(extension);
            let value = call(
                &mut socket,
                1,
                "Extensions.loadUnpacked",
                &serde_json::json!({ "path": extension }),
                Duration::from_secs(20),
            )?;
            let loaded = value
                .pointer("/result/id")
                .and_then(serde_json::Value::as_str);
            if loaded.is_none() || loaded != super::super::extension_id().as_deref() {
                return Err(std::io::Error::other(format!(
                    "Chrome loaded something else: {value}"
                )));
            }
            Ok(())
        })();
        if let Err(error) = &loaded {
            tracing::warn!(%error, "could not load the Chrome helper");
            stop.finish();
        } else {
            stop.keep();
        }
        loaded
    }

    fn launch_lock() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        LOCK.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn free_port() -> std::io::Result<u16> {
        let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
        let port = listener.local_addr()?.port();
        drop(listener);
        Ok(port)
    }

    fn browser_socket(port: u16) -> std::io::Result<String> {
        let deadline = Instant::now() + Duration::from_secs(25);
        let mut last = std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "Chrome did not open its debugging port",
        );
        while Instant::now() < deadline {
            match http_get(port, "/json/version") {
                Ok(body) => {
                    if let Some(url) = socket_url(&body) {
                        return Ok(url);
                    }
                    last = std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "Chrome did not name its debugging connection",
                    );
                }
                Err(error) => {
                    last = error;
                    wait_briefly(Duration::from_millis(200));
                }
            }
        }
        Err(last)
    }

    fn socket_url(body: &str) -> Option<String> {
        let start = body.find('{')?;
        let end = body.rfind('}')?;
        let value: serde_json::Value = serde_json::from_str(&body[start..=end]).ok()?;
        value
            .get("webSocketDebuggerUrl")
            .and_then(|url| url.as_str())
            .map(str::to_owned)
    }

    fn http_get(port: u16, path: &str) -> std::io::Result<String> {
        let address = SocketAddr::from(([127, 0, 0, 1], port));
        let mut stream = TcpStream::connect_timeout(&address, Duration::from_millis(400))?;
        stream.set_read_timeout(Some(Duration::from_secs(2)))?;
        stream.set_write_timeout(Some(Duration::from_secs(2)))?;
        let request =
            format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
        stream.write_all(request.as_bytes())?;
        let mut body = Vec::new();
        let mut buf = [0_u8; 4096];
        loop {
            match stream.read(&mut buf) {
                Ok(0) => break,
                Ok(read) => body.extend_from_slice(&buf[..read]),
                Err(error)
                    if error.kind() == std::io::ErrorKind::TimedOut
                        || error.kind() == std::io::ErrorKind::WouldBlock =>
                {
                    break;
                }
                Err(error) => return Err(error),
            }
            if body.len() > 1_000_000 {
                break;
            }
        }
        String::from_utf8(body)
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))
    }

    struct Socket {
        stream: TcpStream,
        pending: Vec<u8>,
    }

    fn connect_socket(url: &str) -> std::io::Result<Socket> {
        let rest = url.strip_prefix("ws://").ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "unexpected debugging address",
            )
        })?;
        let (host, path) = rest.split_once('/').ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "unexpected debugging address",
            )
        })?;
        let (name, port) = host.split_once(':').ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "unexpected debugging address",
            )
        })?;
        if name != "127.0.0.1" && name != "localhost" {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "the debugging connection stays on this computer",
            ));
        }
        let port: u16 = port
            .parse()
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
        let address = SocketAddr::from(([127, 0, 0, 1], port));
        let mut stream = TcpStream::connect_timeout(&address, Duration::from_secs(5))?;
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        stream.set_write_timeout(Some(Duration::from_secs(5)))?;
        let mut key = [0_u8; 16];
        getrandom::fill(&mut key).map_err(std::io::Error::other)?;
        let key = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, key);
        let request = format!(
            "GET /{path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        stream.write_all(request.as_bytes())?;
        let mut socket = Socket {
            stream,
            pending: Vec::new(),
        };
        let header = socket.read_until(b"\r\n\r\n", 8192)?;
        if !header.starts_with("HTTP/1.1 101") && !header.contains(" 101 ") {
            return Err(std::io::Error::new(
                std::io::ErrorKind::ConnectionRefused,
                "Chrome did not accept the debugging connection",
            ));
        }
        Ok(socket)
    }

    impl Socket {
        fn read_until(&mut self, marker: &[u8], limit: usize) -> std::io::Result<String> {
            loop {
                if let Some(end) = self
                    .pending
                    .windows(marker.len())
                    .position(|window| window == marker)
                {
                    let header: Vec<u8> = self.pending.drain(..end + marker.len()).collect();
                    return String::from_utf8(header).map_err(|error| {
                        std::io::Error::new(std::io::ErrorKind::InvalidData, error)
                    });
                }
                if self.pending.len() > limit {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "the debugging greeting was too long",
                    ));
                }
                self.pull()?;
            }
        }

        fn pull(&mut self) -> std::io::Result<()> {
            let mut buf = [0_u8; 4096];
            let read = self.stream.read(&mut buf)?;
            if read == 0 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "chrome closed the debugging connection",
                ));
            }
            self.pending.extend_from_slice(&buf[..read]);
            Ok(())
        }

        fn read_exact(&mut self, count: usize) -> std::io::Result<Vec<u8>> {
            while self.pending.len() < count {
                self.pull()?;
            }
            Ok(self.pending.drain(..count).collect())
        }

        fn send_text(&mut self, text: &str) -> std::io::Result<()> {
            let payload = text.as_bytes();
            if payload.len() > 65_535 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "debugging message is too long",
                ));
            }
            let mut mask = [0_u8; 4];
            getrandom::fill(&mut mask).map_err(std::io::Error::other)?;
            let mut frame = Vec::with_capacity(payload.len() + 8);
            frame.push(0x81);
            if payload.len() < 126 {
                frame.push(0x80 | u8::try_from(payload.len()).unwrap_or(0));
            } else {
                frame.push(0x80 | 0x7e);
                let len = u16::try_from(payload.len()).unwrap_or(0);
                frame.extend_from_slice(&len.to_be_bytes());
            }
            frame.extend_from_slice(&mask);
            frame.extend(
                payload
                    .iter()
                    .enumerate()
                    .map(|(index, byte)| byte ^ mask[index % 4]),
            );
            self.stream.write_all(&frame)?;
            self.stream.flush()
        }

        fn next_text(&mut self) -> std::io::Result<String> {
            loop {
                let header = self.read_exact(2)?;
                let opcode = header[0] & 0x0f;
                let mut length = usize::from(header[1] & 0x7f);
                if length == 126 {
                    let bytes = self.read_exact(2)?;
                    length = usize::from(u16::from_be_bytes([bytes[0], bytes[1]]));
                } else if length == 127 {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "debugging message is too long",
                    ));
                }
                if length > 1_000_000 {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "debugging message is too long",
                    ));
                }
                if header[1] & 0x80 != 0 {
                    let _mask = self.read_exact(4)?;
                }
                let payload = self.read_exact(length)?;
                match opcode {
                    0x1 => {
                        return String::from_utf8(payload).map_err(|error| {
                            std::io::Error::new(std::io::ErrorKind::InvalidData, error)
                        });
                    }
                    0x8 => {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::ConnectionAborted,
                            "chrome closed the debugging connection",
                        ));
                    }
                    0x9 => self.send_pong(&payload)?,
                    _ => {}
                }
            }
        }

        fn send_pong(&mut self, payload: &[u8]) -> std::io::Result<()> {
            if payload.len() > 125 {
                return Ok(());
            }
            let mut mask = [0_u8; 4];
            getrandom::fill(&mut mask).map_err(std::io::Error::other)?;
            let mut frame = Vec::with_capacity(payload.len() + 6);
            frame.push(0x8A);
            frame.push(0x80 | u8::try_from(payload.len()).unwrap_or(0));
            frame.extend_from_slice(&mask);
            frame.extend(
                payload
                    .iter()
                    .enumerate()
                    .map(|(index, byte)| byte ^ mask[index % 4]),
            );
            self.stream.write_all(&frame)?;
            self.stream.flush()
        }
    }

    fn call(
        socket: &mut Socket,
        id: i64,
        method: &str,
        params: &serde_json::Value,
        limit: Duration,
    ) -> std::io::Result<serde_json::Value> {
        let message = serde_json::json!({ "id": id, "method": method, "params": params });
        socket.send_text(&message.to_string())?;
        let deadline = Instant::now() + limit;
        while Instant::now() < deadline {
            let remaining = deadline.saturating_duration_since(Instant::now());
            socket
                .stream
                .set_read_timeout(Some(remaining.min(Duration::from_secs(5))))?;
            let text = match socket.next_text() {
                Ok(text) => text,
                Err(error)
                    if error.kind() == std::io::ErrorKind::TimedOut
                        || error.kind() == std::io::ErrorKind::WouldBlock =>
                {
                    continue;
                }
                Err(error) => return Err(error),
            };
            let value: serde_json::Value = serde_json::from_str(&text)
                .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
            if value.get("id").and_then(serde_json::Value::as_i64) != Some(id) {
                continue;
            }
            if let Some(error) = value.get("error") {
                return Err(std::io::Error::other(format!(
                    "Chrome could not {method}: {error}"
                )));
            }
            return Ok(value);
        }
        Err(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            format!("Chrome did not answer {method}"),
        ))
    }

    fn wait_briefly(limit: Duration) {
        let Ok(listener) = std::net::TcpListener::bind("127.0.0.1:0") else {
            return;
        };
        let Ok(address) = listener.local_addr() else {
            return;
        };
        let Ok(mut stream) = TcpStream::connect_timeout(&address, Duration::from_millis(200))
        else {
            return;
        };
        let _ = stream.set_read_timeout(Some(limit));
        let mut buf = [0_u8; 1];
        let _ = stream.read(&mut buf);
    }

    fn profile_needles(profile: &Path) -> Vec<String> {
        let shown = profile.display().to_string();
        let mut needles = vec![format!("user-data-dir={shown}")];
        if let Some(rest) = shown.strip_prefix("/private") {
            needles.push(format!("user-data-dir={rest}"));
        } else {
            needles.push(format!("user-data-dir=/private{shown}"));
        }
        needles
    }

    fn profile_running(profile: &Path) -> bool {
        !profile_pids(profile).is_empty()
    }

    pub(super) fn helper_running(profile: &Path) -> bool {
        profile_processes(profile)
            .iter()
            .any(|(_, command)| command.contains("--remote-debugging-port="))
    }

    /// Asks Chrome to quit, so it can save its tabs and sign-ins, and forces it
    /// only when it does not.
    pub(super) fn quit_profile(profile: &Path) {
        if !profile_running(profile) {
            return;
        }
        signal_profile(profile, nix::sys::signal::Signal::SIGTERM);
        if !wait_until_profile_exits(profile, Duration::from_secs(5)) {
            stop_profile_processes(profile);
            let _ = wait_until_profile_exits(profile, Duration::from_secs(2));
        }
    }

    /// Returns false when Chrome is still running at the end.
    fn wait_until_profile_exits(profile: &Path, limit: Duration) -> bool {
        let deadline = Instant::now() + limit;
        while profile_running(profile) {
            if Instant::now() >= deadline {
                return false;
            }
            wait_briefly(Duration::from_millis(200));
        }
        true
    }

    struct StopChrome {
        profile: PathBuf,
        child: Option<std::process::Child>,
        keep: bool,
    }

    impl StopChrome {
        /// Leaves this Chrome running. Drop must not quit the window Sovra drives.
        fn keep(&mut self) {
            self.keep = true;
            if let Some(mut child) = self.child.take() {
                // Waits for the person to close the window, so the finished
                // process does not linger in the process list.
                let _ = std::thread::Builder::new()
                    .name("sovra-chrome-window".to_owned())
                    .spawn(move || child.wait());
            }
        }

        fn finish(&mut self) {
            quit_profile(&self.profile);
            if let Some(mut child) = self.child.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }

    impl Drop for StopChrome {
        fn drop(&mut self) {
            if self.keep {
                return;
            }
            self.finish();
        }
    }

    fn signal_profile(profile: &Path, signal: nix::sys::signal::Signal) {
        for pid in profile_pids(profile) {
            let _ = nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), signal);
        }
    }

    fn stop_profile_processes(profile: &Path) {
        signal_profile(profile, nix::sys::signal::Signal::SIGKILL);
    }

    fn profile_pids(profile: &Path) -> Vec<i32> {
        profile_processes(profile)
            .into_iter()
            .map(|(pid, _)| pid)
            .collect()
    }

    fn profile_processes(profile: &Path) -> Vec<(i32, String)> {
        if !profile_allowed(profile) {
            return Vec::new();
        }
        let Ok(output) = Command::new("/bin/ps")
            .args(["-ax", "-ww", "-o", "pid=,command="])
            .output()
        else {
            return Vec::new();
        };
        let text = String::from_utf8_lossy(&output.stdout);
        let needles = profile_needles(profile);
        text.lines()
            .filter(|line| names_profile(line, &needles))
            .filter_map(|line| {
                let (pid, command) = line.trim_start().split_once(' ')?;
                let pid = pid.parse::<i32>().ok().filter(|pid| *pid > 0)?;
                Some((pid, command.to_owned()))
            })
            .collect()
    }

    /// The whole folder name, so `chrome-profile` does not match a longer one.
    fn names_profile(line: &str, needles: &[String]) -> bool {
        needles.iter().any(|needle| {
            line.match_indices(needle.as_str()).any(|(at, found)| {
                line[at + found.len()..]
                    .chars()
                    .next()
                    .is_none_or(char::is_whitespace)
            })
        })
    }
}
