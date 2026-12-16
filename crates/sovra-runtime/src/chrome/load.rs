//! Loads the staged helper into Sovra's own Chrome profile.
//!
//! Chrome's `Extensions.loadUnpacked` records the helper in that one process.
//! The process stays open: it is the window Sovra drives. Quitting it would
//! leave the helper out of every Chrome the person can see. The daily Chrome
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
        "--window-size=640,420".to_owned(),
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

/// The Sovra Chrome window is still open for this profile.
pub(crate) fn window_open(profile: &Path) -> bool {
    #[cfg(unix)]
    {
        unix::profile_running(profile)
    }
    #[cfg(not(unix))]
    {
        let _ = profile;
        false
    }
}

/// Closes only the Sovra profile window. The daily Chrome profile is ignored.
#[cfg(test)]
pub(crate) fn close_window(profile: &Path) {
    #[cfg(unix)]
    {
        unix::stop_profile_processes(profile);
    }
    #[cfg(not(unix))]
    {
        let _ = profile;
    }
}

/// Opens the already installed helper when its window is not up.
pub(crate) fn open_installed_window(paths: &ChromePaths) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        unix::open_window(paths)
    }
    #[cfg(not(unix))]
    {
        let _ = paths;
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "this computer opens the Chrome helper with its own tools",
        ))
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
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        {
            use std::os::unix::process::CommandExt as _;
            command.process_group(0);
        }
        let child = command.spawn()?;
        let pid = i32::try_from(child.id()).ok();
        let mut stop = StopChrome {
            pid,
            profile: profile.clone(),
            child: Some(child),
            keep: false,
        };
        if stop.pid.is_none() {
            stop.finish();
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "could not watch the Chrome setup process",
            ));
        }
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
            tracing::debug!(result = %value, "loaded the Chrome helper");
            drop(socket);
            // This process is the window Sovra drives. Closing it removes the
            // helper from the only Chrome that has it.
            if !wait_until_helper_saved(&profile, Duration::from_secs(20)) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "Chrome did not keep the helper in the open window",
                ));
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

    /// Opens the Sovra profile without a debugging port and leaves it open.
    pub(super) fn open_window(paths: &ChromePaths) -> std::io::Result<()> {
        if !paths.chrome_binary.is_file() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "Google Chrome is not on this computer",
            ));
        }
        if !profile_allowed(&paths.config_dir) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "the Chrome helper only opens in Sovra's own profile",
            ));
        }
        let _guard = launch_lock();
        let profile = paths
            .config_dir
            .canonicalize()
            .unwrap_or_else(|_| paths.config_dir.clone());
        if profile_running(&profile) {
            return Ok(());
        }
        let args = vec![
            format!("--user-data-dir={}", profile.display()),
            "--no-first-run".to_owned(),
            "--no-default-browser-check".to_owned(),
            "--disable-sync".to_owned(),
            "--window-position=40,40".to_owned(),
            "--window-size=640,420".to_owned(),
            "--new-window".to_owned(),
            "about:blank".to_owned(),
        ];
        if let Some(flag) = forbidden_flag(&args) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("refusing to launch Chrome with {flag}"),
            ));
        }
        let mut command = Command::new(&paths.chrome_binary);
        command
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        {
            use std::os::unix::process::CommandExt as _;
            command.process_group(0);
        }
        let child = command.spawn()?;
        let mut stop = StopChrome {
            pid: i32::try_from(child.id()).ok(),
            profile: profile.clone(),
            child: Some(child),
            keep: false,
        };
        if wait_until_running(&profile, Duration::from_secs(20)) {
            stop.keep();
            Ok(())
        } else {
            stop.finish();
            Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "the Sovra Chrome window did not stay open",
            ))
        }
    }

    fn wait_until_helper_saved(profile: &Path, limit: Duration) -> bool {
        let deadline = Instant::now() + limit;
        while Instant::now() < deadline {
            if super::super::extension_loaded(profile) && profile_running(profile) {
                return true;
            }
            if !profile_running(profile) {
                return false;
            }
            wait_briefly(Duration::from_millis(250));
        }
        super::super::extension_loaded(profile) && profile_running(profile)
    }

    fn wait_until_running(profile: &Path, limit: Duration) -> bool {
        let deadline = Instant::now() + limit;
        while Instant::now() < deadline {
            if profile_running(profile) {
                return true;
            }
            wait_briefly(Duration::from_millis(250));
        }
        profile_running(profile)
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

    pub(super) fn profile_running(profile: &Path) -> bool {
        if !profile_allowed(profile) {
            return false;
        }
        let Ok(output) = Command::new("/bin/ps")
            .args(["-ax", "-o", "pid=,command="])
            .output()
        else {
            return false;
        };
        let text = String::from_utf8_lossy(&output.stdout);
        let needles = profile_needles(profile);
        text.lines()
            .any(|line| needles.iter().any(|needle| line.contains(needle)))
    }

    /// Waits until Chrome has left this profile, then gives the preference
    /// file a moment to appear. Returns false when Chrome is still running.
    fn wait_until_profile_exits(profile: &Path, limit: Duration) -> bool {
        let deadline = Instant::now() + limit;
        loop {
            if !profile_running(profile) {
                let mut checks = 0;
                while checks < 8 && Instant::now() < deadline {
                    if super::super::extension_loaded(profile) {
                        return true;
                    }
                    wait_briefly(Duration::from_millis(250));
                    checks += 1;
                }
                return !profile_running(profile);
            }
            if Instant::now() >= deadline {
                return false;
            }
            wait_briefly(Duration::from_millis(300));
        }
    }

    struct StopChrome {
        pid: Option<i32>,
        profile: PathBuf,
        child: Option<std::process::Child>,
        keep: bool,
    }

    impl StopChrome {
        /// Leaves this Chrome running. Drop must not quit the window Sovra drives.
        fn keep(&mut self) {
            self.keep = true;
            self.pid = None;
            drop(self.child.take());
        }

        fn finish(&mut self) {
            // A normal quit lets Chrome save the helper. Force it only after
            // that chance has passed.
            self.signal(nix::sys::signal::Signal::SIGTERM);
            if !wait_until_profile_exits(&self.profile, Duration::from_secs(5)) {
                self.signal(nix::sys::signal::Signal::SIGKILL);
                let _ = wait_until_profile_exits(&self.profile, Duration::from_secs(2));
            }
            if let Some(mut child) = self.child.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
            self.pid = None;
            stop_profile_processes(&self.profile);
        }

        fn signal(&self, signal: nix::sys::signal::Signal) {
            if let Some(pid) = self.pid
                && pid > 0
            {
                let _ = nix::sys::signal::kill(nix::unistd::Pid::from_raw(-pid), signal);
                let _ = nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), signal);
            }
            signal_profile(&self.profile, signal);
        }
    }

    impl Drop for StopChrome {
        fn drop(&mut self) {
            if self.keep {
                return;
            }
            if self.pid.is_some() || self.child.is_some() {
                self.finish();
            } else {
                stop_profile_processes(&self.profile);
            }
        }
    }

    fn signal_profile(profile: &Path, signal: nix::sys::signal::Signal) {
        for pid in profile_pids(profile) {
            let _ = nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), signal);
        }
    }

    pub(super) fn stop_profile_processes(profile: &Path) {
        signal_profile(profile, nix::sys::signal::Signal::SIGKILL);
    }

    fn profile_pids(profile: &Path) -> Vec<i32> {
        if !profile_allowed(profile) {
            return Vec::new();
        }
        let Ok(output) = Command::new("/bin/ps")
            .args(["-ax", "-o", "pid=,command="])
            .output()
        else {
            return Vec::new();
        };
        let text = String::from_utf8_lossy(&output.stdout);
        let needles = profile_needles(profile);
        let mut pids = Vec::new();
        for line in text.lines() {
            if !needles.iter().any(|needle| line.contains(needle)) {
                continue;
            }
            let Some(pid) = line
                .split_whitespace()
                .next()
                .and_then(|pid| pid.parse::<i32>().ok())
            else {
                continue;
            };
            if pid > 0 {
                pids.push(pid);
            }
        }
        pids
    }
}
