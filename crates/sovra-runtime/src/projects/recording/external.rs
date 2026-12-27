//! Explicit, local-only screen or output capture. A missing device fails
//! instead of falling back to the default microphone, camera or another host.
use sovra_core::{
    projects::{MAX_RECORDING_BYTES, MAX_RECORDING_SECS, RecordingSource},
    voice::{AudioControl, AudioInputStatus},
};
use std::{
    fs::File,
    io::{Read as _, Write as _},
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError},
    time::{Duration, Instant},
};

const INSTALL: &str = "Install FFmpeg to record this source, then reopen Sovra and try again.";
const CANCELLED: &str = "Recording cancelled.";
const STOP_FAILED: &str =
    "Sovra couldn’t finish the recording. Check your free space and try again.";
const INTERVAL: Duration = Duration::from_millis(100);
const START_LIMIT: Duration = Duration::from_secs(30);
const STOP_LIMIT: Duration = Duration::from_secs(5);

#[cfg(any(target_os = "linux", test))]
fn x11_display(display: Option<&str>) -> Result<&str, String> {
    let number = |part: &str| {
        !part.is_empty() && part.len() <= 5 && part.bytes().all(|b| b.is_ascii_digit())
    };
    if let Some(display) = display
        && let Some(s) = display.strip_prefix(':')
        && s.split_once('.')
            .map_or_else(|| number(s), |(a, b)| number(a) && number(b))
    {
        return Ok(display);
    }
    Err("Screen recording requires a local X11 desktop. Wayland needs a screen picker that isn’t available here. You can still take notes.".into())
}

#[cfg(any(target_os = "macos", test))]
fn mac_input(source: RecordingSource, selector: Option<&str>) -> Result<&str, String> {
    match (source, selector) {
        (RecordingSource::Screen, _) => Ok("Capture screen 0"),
        (RecordingSource::System, Some(name @ ("BlackHole 2ch" | "BlackHole 16ch" | "BlackHole 64ch"))) => Ok(name),
        _ => Err("Computer audio needs a configured BlackHole output monitor on this Mac. You can still take notes.".into()),
    }
}

// AVFoundation matches names by prefix, including video cameras before
// screens. Refuse ambiguous matches. Recent FFmpeg adds IDs after the name.
#[cfg(any(target_os = "macos", test))]
fn unambiguous_mac_input(list: &str, expected: &str) -> bool {
    let mut matches = list.lines().filter_map(|line| {
        let (_, row) = line.split_once("] [")?;
        let (index, name) = row.split_once("] ")?;
        if index.parse::<usize>().is_err() || !name.starts_with(expected) {
            return None;
        }
        Some(name.split_once("  [uid:").map_or(name, |(name, _)| name))
    });
    matches.next() == Some(expected) && matches.next().is_none()
}

#[cfg(target_os = "macos")]
fn check_mac_input(expected: &str, controls: &Receiver<AudioControl>) -> Result<(), String> {
    const FAILED: &str = "Couldn’t identify a single recording device. Check the screen or audio device and try again.";
    // Listing devices deliberately exits with a nonzero status. Keep
    // identifying details in memory only and never print them in an error.
    let mut probe = Recorder(
        Command::new("ffmpeg")
            .args([
                "-hide_banner",
                "-nostdin",
                "-f",
                "avfoundation",
                "-list_devices",
                "true",
                "-i",
                "",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .env_remove("FFREPORT")
            .env_remove("AV_LOG_FORCE_COLOR")
            .spawn()
            .map_err(|err| spawn_error(&err, FAILED))?,
    );
    let deadline = Instant::now() + STOP_LIMIT;
    while probe.0.try_wait().map_err(|_| FAILED)?.is_none() {
        pending(controls)?;
        if Instant::now() >= deadline {
            return Err(FAILED.into());
        }
        std::thread::park_timeout(INTERVAL);
    }
    let mut devices = String::new();
    probe
        .0
        .stderr
        .take()
        .ok_or(FAILED)?
        .take(65_537)
        .read_to_string(&mut devices)
        .map_err(|_| FAILED)?;
    if devices.len() > 65_536 || !unambiguous_mac_input(&devices, expected) {
        return Err(FAILED.into());
    }
    Ok(())
}

fn setup(source: RecordingSource, selector: Option<&str>) -> Result<Command, String> {
    let mut command = Command::new("ffmpeg");
    command
        .args(["-hide_banner", "-loglevel", "error", "-nostats", "-n"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        // Disable inherited diagnostics that could copy recording metadata.
        .env_remove("FFREPORT");
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    let _ = selector;
    match source {
        RecordingSource::Screen => {
            #[cfg(target_os = "linux")]
            command.args([
                "-f",
                "x11grab",
                "-framerate",
                "12",
                "-i",
                x11_display(selector)?,
            ]);
            #[cfg(target_os = "windows")]
            command.args(["-f", "gdigrab", "-framerate", "12", "-i", "desktop"]);
            #[cfg(target_os = "macos")]
            command.args([
                "-f",
                "avfoundation",
                "-framerate",
                "12",
                "-capture_cursor",
                "1",
                "-i",
                &format!("{}:none", mac_input(source, selector)?),
            ]);
            #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
            return Err("Screen recording is unavailable on this computer.".into());
        }
        RecordingSource::System => {
            #[cfg(target_os = "linux")]
            command.args(["-f", "pulse", "-i", "@DEFAULT_MONITOR@"]);
            #[cfg(target_os = "macos")]
            {
                let name = mac_input(source, selector)?;
                command.args(["-f", "avfoundation", "-i", &format!("none:{name}")]);
            }
            #[cfg(not(any(target_os = "linux", target_os = "macos")))]
            return Err("Computer audio is unavailable from this recorder.".into());
        }
        RecordingSource::Microphone => return Err("Choose the microphone recorder instead.".into()),
    }
    Ok(command)
}

fn output(command: &mut Command, path: &Path, source: RecordingSource) {
    if source == RecordingSource::Screen {
        // Matroska clusters are emitted frequently so a still screen also
        // yields an observable frame before the startup deadline.
        let filter = concat!(
            "scale=w='min(1920,iw)':h='min(1080,ih)':",
            "force_original_aspect_ratio=decrease:force_divisible_by=2"
        );
        command
            .args(["-map", "0:v:0", "-an", "-vf", filter])
            .args(["-c:v", "mpeg4", "-q:v", "3", "-pix_fmt", "yuv420p"])
            .args(["-g", "24", "-threads", "2", "-cluster_time_limit", "250"])
            .args(["-f", "matroska"]);
    } else {
        command.args([
            "-map",
            "0:a:0",
            "-vn",
            "-ar",
            "16000",
            "-ac",
            "1",
            "-c:a",
            "pcm_s16le",
            "-f",
            "wav",
        ]);
    }
    // FFmpeg may exceed -fs by one packet. Reserve space for that packet
    // and the container trailer, then check the actual file before accepting.
    command
        .args([
            "-flush_packets",
            "1",
            "-t",
            &MAX_RECORDING_SECS.to_string(),
            "-fs",
            &(MAX_RECORDING_BYTES - 8_000_000).to_string(),
        ])
        .arg(path);
}

fn started(prefix: &[u8], source: RecordingSource) -> bool {
    // A device can fail after writing its header. Require payload too.
    let marker = match source {
        RecordingSource::Screen if prefix.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) => {
            &[0x1f, 0x43, 0xb6, 0x75]
        }
        RecordingSource::System | RecordingSource::Microphone
            if prefix.starts_with(b"RIFF") && prefix.get(8..12) == Some(b"WAVE") =>
        {
            b"data"
        }
        _ => return false,
    };
    prefix
        .windows(4)
        .position(|slice| slice == marker)
        .is_some_and(|index| prefix.len() > index + 32)
}

pub(super) fn has_data(path: &Path, source: RecordingSource) -> bool {
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    has_data_file(&mut file, source)
}

pub(super) fn has_data_file(file: &mut File, source: RecordingSource) -> bool {
    let mut prefix = [0u8; 8192];
    let mut filled = 0;
    while filled < prefix.len() {
        match file.read(&mut prefix[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return false,
        }
    }
    started(&prefix[..filled], source)
}

/// The blocking worker is the sole owner of the recorder. Cancellation,
/// disconnection and early returns must also reap the child.
struct Recorder(Child);

impl Drop for Recorder {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

impl Recorder {
    fn finish(&mut self) -> Result<(), String> {
        if let Some(mut input) = self.0.stdin.take() {
            // FFmpeg's interactive quit flushes delayed frames and writes
            // the trailer. Closing stdin alone would keep recording.
            let _ = input.write_all(b"q\n");
        }
        let stop = Instant::now();
        while stop.elapsed() < STOP_LIMIT {
            if let Some(exit) = self.0.try_wait().map_err(|_| STOP_FAILED.to_owned())? {
                return if exit.success() {
                    Ok(())
                } else {
                    Err(STOP_FAILED.into())
                };
            }
            std::thread::park_timeout(INTERVAL);
        }
        Err(STOP_FAILED.into())
    }
}

fn pending(controls: &Receiver<AudioControl>) -> Result<(), String> {
    loop {
        match controls.try_recv() {
            Err(TryRecvError::Empty) => return Ok(()),
            Ok(AudioControl::Resume) => {}
            Ok(AudioControl::Cancel) | Err(TryRecvError::Disconnected) => {
                return Err(CANCELLED.into());
            }
            Ok(AudioControl::Finish | AudioControl::Pause) => {
                return Err("Stopped before recording started.".into());
            }
        }
    }
}

fn spawn_error(error: &std::io::Error, failed: &str) -> String {
    if error.kind() == std::io::ErrorKind::NotFound {
        INSTALL.to_owned()
    } else {
        failed.to_owned()
    }
}

pub(super) fn capture(
    path: &Path,
    source: RecordingSource,
    controls: &Receiver<AudioControl>,
    status: Box<dyn Fn(AudioInputStatus) + Send>,
    selector: Option<&str>,
) -> Result<(), String> {
    let command = setup(source, selector)?;
    #[cfg(target_os = "macos")]
    {
        pending(controls)?;
        check_mac_input(mac_input(source, selector)?, controls)?;
    }
    run(command, path, source, controls, status)
}

fn run(
    mut command: Command,
    path: &Path,
    source: RecordingSource,
    controls: &Receiver<AudioControl>,
    status: impl Fn(AudioInputStatus),
) -> Result<(), String> {
    pending(controls)?;
    if !path.is_absolute() || path.try_exists().unwrap_or(true) {
        return Err(
            "A new recording file couldn’t be created. Choose a writable project folder.".into(),
        );
    }
    output(&mut command, path, source);
    let failed = if source == RecordingSource::Screen {
        "Screen recording couldn’t start. Check that your desktop is available, allow screen recording and try again."
    } else {
        "Computer audio couldn’t start. Check the selected output and its recording permissions."
    };
    let mut child = Recorder(command.spawn().map_err(|err| spawn_error(&err, failed))?);
    let result = monitor(&mut child, path, source, controls, &status, failed);
    drop(child);
    if result.is_err() {
        // The caller supplies a fresh private directory. Never touch
        // pre-existing paths or child outputs before the process exits.
        let _ = std::fs::remove_file(path);
    }
    result
}

fn monitor(
    child: &mut Recorder,
    path: &Path,
    source: RecordingSource,
    controls: &Receiver<AudioControl>,
    status: &dyn Fn(AudioInputStatus),
    failed: &str,
) -> Result<(), String> {
    let start = Instant::now();
    let mut ready = false;
    loop {
        match controls.recv_timeout(INTERVAL) {
            Ok(AudioControl::Cancel) | Err(RecvTimeoutError::Disconnected) => {
                return Err(CANCELLED.into());
            }
            Ok(AudioControl::Finish | AudioControl::Pause) => {
                child.finish()?;
                break;
            }
            Ok(AudioControl::Resume) | Err(RecvTimeoutError::Timeout) => {}
        }
        if let Some(exit) = child.0.try_wait().map_err(|_| STOP_FAILED.to_owned())? {
            if !exit.success() {
                return Err(if ready { STOP_FAILED } else { failed }.into());
            }
            break;
        }
        if !ready && has_data(path, source) {
            ready = true;
            let device = if source == RecordingSource::Screen {
                "Screen"
            } else {
                "Computer audio"
            };
            status(AudioInputStatus::Ready {
                device: device.into(),
            });
        }
        if !ready && start.elapsed() >= START_LIMIT {
            return Err(failed.into());
        }
        if start.elapsed().as_secs() >= MAX_RECORDING_SECS {
            child.finish()?;
            break;
        }
    }
    let size = path.metadata().map_err(|_| failed.to_owned())?.len();
    if size > MAX_RECORDING_BYTES || !has_data(path, source) {
        return Err(if ready { STOP_FAILED } else { failed }.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn only_local_displays_are_accepted() {
        for display in [":0", ":91.0"] {
            assert_eq!(x11_display(Some(display)).unwrap(), display);
        }
        for display in [
            None,
            Some(""),
            Some(":0;stop"),
            Some(":1.0+42,0"),
            Some("host:0"),
            Some(":.."),
            Some("::0"),
        ] {
            assert!(x11_display(display).is_err());
        }
    }

    #[test]
    fn mac_inputs_must_be_explicit_and_unambiguous() {
        assert!(mac_input(RecordingSource::System, None).is_err());
        for device in [
            "default",
            "Built-in microphone",
            "BlackHole 2ch:0",
            "BlackHole",
        ] {
            assert!(mac_input(RecordingSource::System, Some(device)).is_err());
        }
        let name = mac_input(RecordingSource::System, Some("BlackHole 2ch")).unwrap();
        let list = "[AVFoundation @ 0] [0] Capture screen 0\n[AVFoundation @ 0] [1] BlackHole 2ch  [uid:id]";
        assert!(unambiguous_mac_input(list, name));
        assert!(unambiguous_mac_input(list, "Capture screen 0"));
        let ambiguous = format!("{list}\n[AVFoundation @ 0] [2] Capture screen 0 USB");
        assert!(!unambiguous_mac_input(&ambiguous, "Capture screen 0"));
        assert!(!unambiguous_mac_input(list, "BlackHole 16ch"));
        assert!(!unambiguous_mac_input(list, "BlackHole"));
    }

    #[test]
    fn headers_alone_do_not_announce_recording() {
        let mut screen = vec![0x1a, 0x45, 0xdf, 0xa3, 0x1f, 0x43, 0xb6, 0x75];
        let mut audio = b"RIFF0000WAVEdata".to_vec();
        assert!(!started(&screen, RecordingSource::Screen));
        assert!(!started(&audio, RecordingSource::System));
        screen.extend([1; 128]);
        audio.extend([1; 128]);
        assert!(started(&screen, RecordingSource::Screen));
        assert!(started(&audio, RecordingSource::System));
        assert!(!started(&audio, RecordingSource::Screen));
        assert!(!started(&screen, RecordingSource::System));
    }

    #[test]
    fn expired_requests_never_start_a_recorder() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("never.wav");
        let (tx, rx) = mpsc::channel();
        drop(tx);
        let result = run(
            Command::new("missing-app"),
            &path,
            RecordingSource::System,
            &rx,
            Box::new(|_| panic!()),
        );
        assert_eq!(result, Err(CANCELLED.into()));
        assert!(!path.exists());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn output_recording_does_not_substitute_another_input() {
        let cmd = setup(RecordingSource::System, None).unwrap();
        assert_eq!(cmd.get_args().last().unwrap(), "@DEFAULT_MONITOR@");
        assert!(setup(RecordingSource::Screen, None).is_err());
        let cmd = setup(RecordingSource::Screen, Some(":85.0")).unwrap();
        assert_eq!(cmd.get_args().last().unwrap(), ":85.0");
        assert!(setup(RecordingSource::Microphone, None).is_err());
    }
}
