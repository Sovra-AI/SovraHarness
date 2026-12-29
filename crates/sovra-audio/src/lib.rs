//! Native microphone and speaker IO. Each stream lives on its owning runtime
//! blocking job; closing its control channel promptly releases the device.

#[cfg(target_os = "macos")]
mod permission;
mod playback;
mod recording;
#[cfg(target_os = "windows")]
mod windows_permission;

use cpal::{
    FromSample, Sample, SizedSample,
    traits::{DeviceTrait as _, HostTrait as _, StreamTrait as _},
};
use sovra_core::voice::{AudioControl, AudioDevice, AudioError, AudioInputStatus};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, RecvTimeoutError, TryRecvError},
    },
    time::{Duration, Instant},
};

/// Uses the operating system's current default devices, without persisting device identifiers.
#[derive(Debug, Default)]
pub struct NativeAudio;

fn trouble(error: impl std::fmt::Display) -> AudioError {
    AudioError::Device(format!(
        "Audio could not start: {error}. Check your microphone or speakers and the system's microphone permission for Sovra, then try again."
    ))
}

fn input_trouble(error: impl std::fmt::Display) -> AudioError {
    permission_or(trouble(error))
}

fn permission_or(error: AudioError) -> AudioError {
    #[cfg(target_os = "windows")]
    if let Some(issue) = windows_permission::denial() {
        return AudioError::Permission(issue);
    }
    error
}

impl AudioDevice for NativeAudio {
    #[cfg(target_os = "windows")]
    fn open_microphone_settings(&self) -> Result<(), AudioError> {
        open::that("ms-settings:privacy-microphone").map_err(trouble)
    }
    #[cfg(target_os = "macos")]
    fn open_microphone_settings(&self) -> Result<(), AudioError> {
        macos_privacy::open_settings(macos_privacy::Permission::Microphone).map_err(trouble)
    }

    fn record_project(
        &self,
        path: &Path,
        source: sovra_core::projects::RecordingSource,
        controls: &Receiver<AudioControl>,
        status: Box<dyn Fn(AudioInputStatus) + Send>,
    ) -> Result<(), AudioError> {
        recording::record(path, source, controls, &*status)
    }

    fn record(
        &self,
        directory: &Path,
        controls: &Receiver<AudioControl>,
        status: Box<dyn Fn(AudioInputStatus) + Send>,
    ) -> Result<Vec<PathBuf>, AudioError> {
        match controls.try_recv() {
            Ok(AudioControl::Cancel) | Err(TryRecvError::Disconnected) => return Ok(Vec::new()),
            Ok(AudioControl::Finish) => {
                return Err(AudioError::Device(
                    "The microphone hadn't started yet. Choose Start talking and try again.".into(),
                ));
            }
            Ok(AudioControl::Pause | AudioControl::Resume) | Err(TryRecvError::Empty) => {}
        }
        #[cfg(target_os = "macos")]
        if !permission::authorize(controls, &*status)? {
            return Ok(Vec::new());
        }
        #[cfg(target_os = "windows")]
        if let Some(issue) = windows_permission::denial() {
            return Err(AudioError::Permission(issue));
        }
        let device = cpal::default_host()
            .default_input_device()
            .ok_or_else(|| trouble("no microphone is connected"))?;
        let config = device.default_input_config().map_err(input_trouble)?;
        let device_name = device.name().unwrap_or_else(|_| "the microphone".into());
        let rate = config.sample_rate().0;
        if rate == 0 || rate > 192_000 || config.channels() == 0 {
            return Err(trouble("this microphone's format is not supported"));
        }
        let samples = Arc::new(Mutex::new(Vec::with_capacity(rate as usize * 120)));
        let failed = Arc::new(AtomicBool::new(false));
        let stream = match config.sample_format() {
            cpal::SampleFormat::F32 => {
                input::<f32>(&device, &config.into(), samples.clone(), failed.clone())
            }
            cpal::SampleFormat::I16 => {
                input::<i16>(&device, &config.into(), samples.clone(), failed.clone())
            }
            cpal::SampleFormat::U16 => {
                input::<u16>(&device, &config.into(), samples.clone(), failed.clone())
            }
            cpal::SampleFormat::I32 => {
                input::<i32>(&device, &config.into(), samples.clone(), failed.clone())
            }
            _ => return Err(trouble("this microphone's sample format is not supported")),
        }?;
        stream.play().map_err(input_trouble)?;
        status(AudioInputStatus::Ready {
            device: device_name.clone(),
        });
        let start = Instant::now();
        let mut last_level = start;
        loop {
            match controls.recv_timeout(Duration::from_millis(50)) {
                Ok(AudioControl::Finish) => break,
                Ok(AudioControl::Cancel) | Err(RecvTimeoutError::Disconnected) => {
                    return Ok(Vec::new());
                }
                Ok(AudioControl::Pause | AudioControl::Resume) | Err(RecvTimeoutError::Timeout) => {
                }
            }
            if failed.load(Ordering::Relaxed) {
                return Err(input_trouble("the microphone disconnected"));
            }
            if last_level.elapsed() >= Duration::from_millis(100) {
                let captured = samples.lock().map_err(trouble)?;
                let tail = captured.len().saturating_sub(rate as usize / 10);
                status(AudioInputStatus::Level(input_level(&captured[tail..])));
                last_level = Instant::now();
                if captured.is_empty() && start.elapsed() >= Duration::from_secs(5) {
                    return Err(permission_or(AudioError::Device(format!(
                        "No audio reached Sovra from {device_name}. Check microphone access in your computer's privacy settings, then try again."
                    ))));
                }
            }
            if start.elapsed() >= Duration::from_secs(120) {
                break;
            }
        }
        drop(stream);
        let samples = samples.lock().map_err(trouble)?;
        tracing::debug!(device = %device_name, sample_count = samples.len(), sample_rate = rate, peak = peak(&samples), "microphone capture finished");
        let prepared = prepare_recording(&samples, rate).map_err(permission_or)?;
        let mono = resample(&prepared, rate, 16_000);
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 16_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut paths = Vec::new();
        for (index, range) in recording_ranges(&mono).into_iter().enumerate() {
            if !mono[range.clone()]
                .iter()
                .any(|sample| sample.is_finite() && sample.abs() > 1. / 32768.)
            {
                continue;
            }
            let path = directory.join(format!("recording-{index}.wav"));
            let mut writer = hound::WavWriter::create(&path, spec).map_err(trouble)?;
            for sample in &mono[range] {
                writer
                    .write_sample(i16::from_sample(sample.clamp(-1., 1.)))
                    .map_err(trouble)?;
            }
            writer.finalize().map_err(trouble)?;
            paths.push(path);
        }
        Ok(paths)
    }

    fn play(
        &self,
        path: &Path,
        controls: &Receiver<AudioControl>,
        ready: Box<dyn FnOnce() + Send>,
    ) -> Result<(), AudioError> {
        let mut reader = hound::WavReader::open(path).map_err(trouble)?;
        let spec = reader.spec();
        if spec.channels != 1
            || spec.bits_per_sample != 16
            || spec.sample_format != hound::SampleFormat::Int
            || spec.sample_rate != 24_000
            || reader.duration() > 24_000 * 180
        {
            return Err(trouble(
                "the generated voice file has an unsupported format",
            ));
        }
        let samples = reader
            .samples::<i16>()
            .map(|sample| sample.map(f32::from_sample))
            .collect::<Result<Vec<_>, _>>()
            .map_err(trouble)?;
        let device = cpal::default_host()
            .default_output_device()
            .ok_or_else(|| trouble("no speakers are connected"))?;
        let config = device.default_output_config().map_err(trouble)?;
        if config.sample_rate().0 == 0 || config.sample_rate().0 > 192_000 || config.channels() == 0
        {
            return Err(trouble("this speaker's format is not supported"));
        }
        let samples: Arc<[f32]> =
            resample(&samples, spec.sample_rate, config.sample_rate().0).into();
        let done = Arc::new(AtomicBool::new(false));
        let failed = Arc::new(AtomicBool::new(false));
        let paused = Arc::new(AtomicBool::new(false));
        while let Ok(control) = controls.try_recv() {
            match control {
                AudioControl::Pause => paused.store(true, Ordering::Relaxed),
                AudioControl::Resume => paused.store(false, Ordering::Relaxed),
                AudioControl::Cancel | AudioControl::Finish => return Ok(()),
            }
        }
        let stream = match config.sample_format() {
            cpal::SampleFormat::F32 => output::<f32>(
                &device,
                &config.into(),
                samples,
                done.clone(),
                failed.clone(),
                paused.clone(),
            ),
            cpal::SampleFormat::I16 => output::<i16>(
                &device,
                &config.into(),
                samples,
                done.clone(),
                failed.clone(),
                paused.clone(),
            ),
            cpal::SampleFormat::U16 => output::<u16>(
                &device,
                &config.into(),
                samples,
                done.clone(),
                failed.clone(),
                paused.clone(),
            ),
            cpal::SampleFormat::I32 => output::<i32>(
                &device,
                &config.into(),
                samples,
                done.clone(),
                failed.clone(),
                paused.clone(),
            ),
            _ => return Err(trouble("this speaker's sample format is not supported")),
        }?;
        stream.play().map_err(trouble)?;
        ready();
        while !done.load(Ordering::Relaxed) {
            match controls.recv_timeout(Duration::from_millis(50)) {
                Ok(AudioControl::Cancel | AudioControl::Finish)
                | Err(RecvTimeoutError::Disconnected) => break,
                Ok(AudioControl::Pause) => paused.store(true, Ordering::Relaxed),
                Ok(AudioControl::Resume) => paused.store(false, Ordering::Relaxed),
                Err(RecvTimeoutError::Timeout) => {}
            }
            if failed.load(Ordering::Relaxed) {
                return Err(trouble("the speakers disconnected"));
            }
        }
        Ok(())
    }
}

fn peak(samples: &[f32]) -> f32 {
    samples
        .iter()
        .filter(|sample| sample.is_finite())
        .map(|sample| sample.abs())
        .fold(0., f32::max)
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the input meter deliberately quantizes a clamped 0–100 percentage"
)]
fn input_level(samples: &[f32]) -> u8 {
    if samples.is_empty() {
        return 0;
    }
    let count = u32::try_from(samples.len()).expect("the meter uses at most 100 ms of audio");
    let energy = samples
        .iter()
        .filter(|s| s.is_finite())
        .map(|s| f64::from(*s).powi(2))
        .sum::<f64>()
        / f64::from(count);
    if energy <= 0. {
        return 0;
    }
    ((energy.sqrt().log10() * 20. + 90.) / 90. * 100.).clamp(0., 100.) as u8
}

fn prepare_recording(samples: &[f32], rate: u32) -> Result<Vec<f32>, AudioError> {
    if samples.len() < rate as usize / 4 {
        return Err(AudioError::Device("The recording ended before enough audio arrived. Start again, speak, then choose Finish.".into()));
    }
    let peak = peak(samples);
    if peak <= 1. / 32768. {
        return Err(AudioError::Device("The microphone input is silent or too quiet. Check that the microphone is allowed and unmuted, and raise its input volume in Sound settings.".into()));
    }
    // Microphone gain is a system preference. Normalize the captured copy rather
    // than changing that preference or rejecting quiet but usable speech.
    let gain = (0.5 / peak).clamp(1., 64.);
    Ok(samples
        .iter()
        .map(|sample| {
            if sample.is_finite() {
                (sample * gain).clamp(-1., 1.)
            } else {
                0.
            }
        })
        .collect())
}

fn input<T: SizedSample>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    samples: Arc<Mutex<Vec<f32>>>,
    failed: Arc<AtomicBool>,
) -> Result<cpal::Stream, AudioError>
where
    f32: FromSample<T>,
{
    let channels = usize::from(config.channels);
    let channel_count = f32::from(config.channels);
    let limit = config.sample_rate.0 as usize * 120;
    device
        .build_input_stream(
            config,
            move |data: &[T], _| {
                if let Ok(mut samples) = samples.lock() {
                    for frame in data.chunks_exact(channels) {
                        if samples.len() >= limit {
                            break;
                        }
                        samples.push(
                            frame.iter().map(|s| f32::from_sample(*s)).sum::<f32>() / channel_count,
                        );
                    }
                }
            },
            move |_| failed.store(true, Ordering::Relaxed),
            None,
        )
        .map_err(input_trouble)
}

fn output<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    samples: Arc<[f32]>,
    done: Arc<AtomicBool>,
    failed: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
) -> Result<cpal::Stream, AudioError> {
    let channels = usize::from(config.channels);
    let mut position = 0;
    device
        .build_output_stream(
            config,
            move |data: &mut [T], _| {
                // Mark completion on the following callback, after the last buffer played.
                if position >= samples.len() {
                    done.store(true, Ordering::Relaxed);
                }
                for frame in data.chunks_mut(channels) {
                    let sample = if paused.load(Ordering::Relaxed) {
                        0.
                    } else {
                        let sample = samples.get(position).copied().unwrap_or(0.);
                        position += 1;
                        sample
                    };
                    frame.fill(T::from_sample(sample));
                }
            },
            move |_| failed.store(true, Ordering::Relaxed),
            None,
        )
        .map_err(trouble)
}

// The pinned Whisper CLI discards audio after 30 seconds. Prefer a quiet
// 100 ms boundary in the final five seconds, and never discard any samples.
fn recording_ranges(samples: &[f32]) -> Vec<std::ops::Range<usize>> {
    const RATE: usize = 16_000;
    const MAX: usize = 25 * RATE;
    let mut ranges = Vec::new();
    let mut start = 0;
    while start < samples.len() {
        let end = if samples.len() - start <= MAX {
            samples.len()
        } else {
            let search_start = start + 20 * RATE;
            let quiet = samples[search_start..start + MAX]
                .chunks(RATE / 10)
                .enumerate()
                .min_by(|(_, a), (_, b)| {
                    let energy =
                        |values: &[f32]| values.iter().map(|value| value.abs()).sum::<f32>();
                    energy(a).total_cmp(&energy(b))
                })
                .map_or(0, |(index, _)| index);
            search_start + (quiet + 1) * (RATE / 10)
        };
        ranges.push(start..end);
        start = end;
    }
    ranges
}

fn resample(input: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to {
        return input.to_vec();
    }
    let count = input.len() as u64 * u64::from(to) / u64::from(from);
    (0..count)
        .map(|i| {
            let position = i * u64::from(from);
            let left = usize::try_from(position / u64::from(to))
                .expect("the source index fits inside the input slice");
            let remainder = u32::try_from(position % u64::from(to))
                .expect("the remainder is smaller than the u32 sample rate");
            let fraction = f32::from_sample(f64::from(remainder) / f64::from(to));
            let a = input.get(left).copied().unwrap_or(0.);
            let b = input.get(left + 1).copied().unwrap_or(a);
            a + (b - a) * fraction
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quiet_speech_is_preserved_and_normalized_without_accepting_silence() {
        let quiet: Vec<f32> = (0u16..48_000)
            .map(|i| (f32::from(i) * 0.03).sin() * 0.0005)
            .collect();
        let prepared = prepare_recording(&quiet, 48_000).unwrap();
        assert_eq!(prepared.len(), quiet.len());
        assert!(prepared.iter().any(|sample| sample.abs() > 0.005));
        assert!(input_level(&quiet[..4800]) > 0);
        assert_eq!(input_level(&vec![0.; 4800]), 0);
        assert!(prepare_recording(&vec![0.; 48_000], 48_000).is_err());
        assert!(prepare_recording(&vec![f32::NAN; 48_000], 48_000).is_err());
        assert!(prepare_recording(&[0.25; 100], 48_000).is_err());
    }
    #[test]
    fn resampling_preserves_duration_and_dc_signal() {
        let signal = vec![0.25; 48_000];
        let speech = resample(&signal, 48_000, 16_000);
        assert_eq!(speech.len(), 16_000);
        assert!(speech.iter().all(|s| (*s - 0.25).abs() < f32::EPSILON));
        assert_eq!(resample(&speech, 16_000, 24_000).len(), 24_000);
        assert_eq!(resample(&[], 48_000, 16_000), Vec::<f32>::new());
        let interpolated = resample(&[0., 0.5, 1.], 2, 4);
        assert_eq!(interpolated.len(), 6);
        assert!(
            interpolated
                .iter()
                .zip([0., 0.25, 0.5, 0.75, 1., 1.])
                .all(|(actual, expected)| (*actual - expected).abs() < f32::EPSILON)
        );
    }
    #[test]
    fn two_minute_recordings_keep_every_sample_in_whisper_sized_pieces() {
        let mut samples = vec![0.25; 120 * 16_000];
        samples[23 * 16_000..24 * 16_000].fill(0.0);
        let ranges = recording_ranges(&samples);
        assert!(ranges.len() > 4);
        assert!(ranges[0].end >= 23 * 16_000 && ranges[0].end <= 24 * 16_000);
        assert_eq!(ranges.first().unwrap().start, 0);
        assert_eq!(ranges.last().unwrap().end, samples.len());
        assert!(
            ranges
                .iter()
                .all(|range| range.len() <= 25 * 16_000 && !range.is_empty())
        );
        assert!(ranges.windows(2).all(|pair| pair[0].end == pair[1].start));
    }
}
