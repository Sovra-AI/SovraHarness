//! User-started project capture. Device callbacks only downmix and queue
//! bounded blocks. The owning runtime job writes the WAV and closes the device.
use super::{input_level, input_trouble, trouble};
use cpal::{
    FromSample, Sample as _, SizedSample,
    traits::{DeviceTrait as _, HostTrait as _, StreamTrait as _},
};
use sovra_core::{
    projects::{MAX_RECORDING_BYTES, MAX_RECORDING_SECS, RecordingSource},
    voice::{AudioControl, AudioError, AudioInputStatus},
};
use std::{
    fs::{File, OpenOptions},
    io::BufWriter,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TryRecvError},
    },
    time::{Duration, Instant},
};

const BLOCK: usize = 1024;
const QUEUE: usize = 128;

struct Block {
    samples: [f32; BLOCK],
    len: usize,
}

fn capture<T: SizedSample>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    packets: SyncSender<Block>,
    failed: &Arc<AtomicBool>,
) -> Result<cpal::Stream, cpal::BuildStreamError>
where
    f32: FromSample<T>,
{
    let channels = usize::from(config.channels);
    let divisor = f32::from(config.channels);
    let full = failed.clone();
    let disconnected = failed.clone();
    device.build_input_stream(
        config,
        move |data: &[T], _| {
            for part in data.chunks(BLOCK * channels) {
                let mut block = Block {
                    samples: [0.; BLOCK],
                    len: part.len() / channels,
                };
                for (out, frame) in block.samples.iter_mut().zip(part.chunks_exact(channels)) {
                    let sample = frame.iter().map(|s| f32::from_sample(*s)).sum::<f32>() / divisor;
                    *out = if sample.is_finite() {
                        sample.clamp(-1., 1.)
                    } else {
                        0.
                    };
                }
                if packets.try_send(block).is_err() {
                    full.store(true, Ordering::Relaxed);
                    return;
                }
            }
        },
        move |_| disconnected.store(true, Ordering::Relaxed),
        None,
    )
}

fn endpoint(
    source: RecordingSource,
) -> Result<(cpal::Device, cpal::SupportedStreamConfig), AudioError> {
    let host = cpal::default_host();
    match source {
        RecordingSource::Microphone => {
            let device = host
                .default_input_device()
                .ok_or_else(|| input_trouble("no microphone is connected"))?;
            let config = device.default_input_config().map_err(input_trouble)?;
            Ok((device, config))
        }
        #[cfg(target_os = "windows")]
        RecordingSource::System => {
            // CPAL 0.16 sets AUDCLNT_STREAMFLAGS_LOOPBACK for capture on a
            // WASAPI render endpoint. Never fall back to the microphone.
            let device = host
                .default_output_device()
                .ok_or_else(|| trouble("no speakers are connected"))?;
            let config = device.default_output_config().map_err(trouble)?;
            Ok((device, config))
        }
        #[cfg(not(target_os = "windows"))]
        RecordingSource::System => Err(AudioError::Device(
            "Computer sound needs the system recorder.".into(),
        )),
        RecordingSource::Screen => Err(AudioError::Device(
            "Screen recording needs the system recorder.".into(),
        )),
    }
}

fn storage(error: impl std::fmt::Display) -> AudioError {
    AudioError::Device(format!(
        "Couldn’t save the recording. Check the available space and try again. ({error})"
    ))
}

fn limit(rate: u32) -> u64 {
    // Leave room for the WAV header even if a future writer adds metadata.
    (MAX_RECORDING_BYTES.saturating_sub(128) / 2).min(MAX_RECORDING_SECS * u64::from(rate))
}

struct Take {
    writer: hound::WavWriter<BufWriter<File>>,
    remaining: u64,
    audible: bool,
}

impl Take {
    fn new(file: File, rate: u32) -> Result<Self, AudioError> {
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: rate,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        Ok(Self {
            writer: hound::WavWriter::new(BufWriter::new(file), spec).map_err(storage)?,
            remaining: limit(rate),
            audible: false,
        })
    }

    fn write(&mut self, samples: &[f32]) -> Result<(), AudioError> {
        for &sample in samples {
            if self.remaining == 0 {
                break;
            }
            let sample = i16::from_sample(sample);
            self.writer.write_sample(sample).map_err(storage)?;
            self.audible |= sample != 0;
            self.remaining -= 1;
        }
        Ok(())
    }

    fn finish(self) -> Result<(), AudioError> {
        if !self.audible {
            return Err(AudioError::Device(
                "No sound was recorded. Check the selected source and try again.".into(),
            ));
        }
        self.writer.finalize().map_err(storage)
    }
}

/// The caller never owns an existing file, even when opening or setup fails.
fn with_take(
    path: &Path,
    rate: u32,
    run: impl FnOnce(&mut Take) -> Result<bool, AudioError>,
) -> Result<(), AudioError> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let file = options.open(path).map_err(storage)?;
    let result = Take::new(file, rate).and_then(|mut take| {
        if run(&mut take)? {
            take.finish()?;
            Ok(true)
        } else {
            Ok(false)
        }
    });
    if !matches!(result, Ok(true)) {
        std::fs::remove_file(path).map_err(storage)?;
    }
    result.map(|_| ())
}

fn cancelled(controls: &Receiver<AudioControl>) -> Result<bool, AudioError> {
    loop {
        match controls.try_recv() {
            Ok(AudioControl::Cancel) | Err(TryRecvError::Disconnected) => return Ok(true),
            Ok(AudioControl::Finish) => {
                return Err(AudioError::Device(
                    "Recording stopped before any sound arrived.".into(),
                ));
            }
            Ok(AudioControl::Pause | AudioControl::Resume) => {}
            Err(TryRecvError::Empty) => return Ok(false),
        }
    }
}

pub(super) fn record(
    path: &Path,
    source: RecordingSource,
    controls: &Receiver<AudioControl>,
    status: &dyn Fn(AudioInputStatus),
) -> Result<(), AudioError> {
    if cancelled(controls)? {
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    if matches!(source, RecordingSource::Microphone)
        && !super::permission::authorize(controls, status)?
    {
        return Ok(());
    }
    #[cfg(target_os = "windows")]
    if matches!(source, RecordingSource::Microphone)
        && let Some(issue) = super::windows_permission::denial()
    {
        return Err(AudioError::Permission(issue));
    }
    let (device, supported) = endpoint(source)?;
    let name = device.name().unwrap_or_else(|_| "Audio device".into());
    let rate = supported.sample_rate().0;
    if !(1..=192_000).contains(&rate) || supported.channels() == 0 {
        return Err(trouble("unsupported audio format"));
    }
    let config = supported.config();
    let (tx, rx) = mpsc::sync_channel(QUEUE);
    let failed = Arc::new(AtomicBool::new(false));
    let error = |e: String| {
        if matches!(source, RecordingSource::Microphone) {
            input_trouble(e)
        } else {
            trouble(e)
        }
    };
    with_take(path, rate, |take| {
        if cancelled(controls)? {
            return Ok(false);
        }
        let stream = match supported.sample_format() {
            cpal::SampleFormat::F32 => capture::<f32>(&device, &config, tx, &failed),
            cpal::SampleFormat::I16 => capture::<i16>(&device, &config, tx, &failed),
            cpal::SampleFormat::U16 => capture::<u16>(&device, &config, tx, &failed),
            cpal::SampleFormat::I32 => capture::<i32>(&device, &config, tx, &failed),
            _ => return Err(trouble("unsupported audio sample format")),
        }
        .map_err(|e| error(e.to_string()))?;
        if cancelled(controls)? {
            return Ok(false);
        }
        stream.play().map_err(|e| error(e.to_string()))?;
        let started = Instant::now();
        let mut meter = started;
        status(AudioInputStatus::Ready { device: name });
        while take.remaining > 0 && started.elapsed() < Duration::from_secs(MAX_RECORDING_SECS) {
            match controls.recv_timeout(Duration::from_millis(10)) {
                Ok(AudioControl::Cancel) | Err(RecvTimeoutError::Disconnected) => return Ok(false),
                Ok(AudioControl::Finish) => break,
                Ok(AudioControl::Pause) => stream.pause().map_err(trouble)?,
                Ok(AudioControl::Resume) => stream.play().map_err(trouble)?,
                Err(RecvTimeoutError::Timeout) => {}
            }
            if failed.load(Ordering::Relaxed) {
                return Err(error(
                    "the audio source disconnected or recording fell behind".into(),
                ));
            }
            for block in rx.try_iter().take(QUEUE) {
                let samples = &block.samples[..block.len];
                take.write(samples)?;
                if meter.elapsed() >= Duration::from_millis(100) {
                    status(AudioInputStatus::Level(input_level(samples)));
                    meter = Instant::now();
                }
            }
        }
        drop(stream);
        for block in rx.try_iter() {
            take.write(&block.samples[..block.len])?;
        }
        Ok(true)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "sovra-project-audio-{}-{name}.wav",
            std::process::id()
        ))
    }

    #[test]
    fn project_recording_is_one_playable_bounded_wav() {
        let output = path("complete");
        assert_eq!(limit(48_000), 48_000 * MAX_RECORDING_SECS);
        assert!(limit(192_000) * 2 + 128 <= MAX_RECORDING_BYTES);
        with_take(&output, 48_000, |take| {
            take.remaining = 3;
            take.write(&[0., 0.5])?;
            take.write(&[-0.5, 0.5])?;
            assert_eq!(take.remaining, 0);
            Ok(true)
        })
        .unwrap();
        let mut wav = hound::WavReader::open(&output).unwrap();
        assert_eq!(wav.spec().sample_rate, 48_000);
        assert_eq!(wav.spec().channels, 1);
        assert_eq!(wav.duration(), 3);
        assert_eq!(
            wav.samples::<i16>().collect::<Result<Vec<_>, _>>().unwrap(),
            [0, 16384, -16384]
        );
        drop(wav);
        let original = std::fs::read(&output).unwrap();
        assert!(with_take(&output, 48_000, |_| panic!("existing take")).is_err());
        assert_eq!(std::fs::read(&output).unwrap(), original);
        std::fs::remove_file(output).unwrap();
    }

    #[test]
    fn cancelled_failed_and_silent_takes_leave_no_partial_file() {
        let output = path("discard");
        with_take(&output, 44_100, |take| {
            take.write(&[0.2])?;
            Ok(false)
        })
        .unwrap();
        assert!(!output.exists());
        assert!(with_take(&output, 44_100, |_| Err(trouble("disconnected"))).is_err());
        assert!(!output.exists());
        assert!(
            with_take(&output, 44_100, |take| {
                take.write(&[0.; 128])?;
                Ok(true)
            })
            .is_err()
        );
        assert!(!output.exists());
    }

    #[test]
    fn stop_before_start_never_accesses_a_device() {
        let output = path("stopped");
        for cmd in [None, Some(AudioControl::Cancel), Some(AudioControl::Finish)] {
            let (tx, rx) = mpsc::channel();
            if let Some(cmd) = cmd {
                tx.send(cmd).unwrap();
            }
            drop(tx);
            let result = record(&output, RecordingSource::Microphone, &rx, &|_| {
                panic!("unexpected status")
            });
            assert_eq!(result.is_err(), cmd == Some(AudioControl::Finish));
            assert!(!output.exists());
        }
    }
}
