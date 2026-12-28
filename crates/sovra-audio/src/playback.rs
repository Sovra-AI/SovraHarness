//! Streaming local WAV playback behind `sovra_core::media_playback::AudioPlaybackDevice`.
//!
//! Reads bounded chunks from disk via `hound::WavReader` so multi-hundred-megabyte
//! recordings play immediately with constant memory. Never performs disk IO on the
//! real-time audio callback thread.

use std::collections::VecDeque;
use std::fs::File;
use std::io::BufReader;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait as _, HostTrait as _, StreamTrait as _};
use cpal::{FromSample, Sample as _, SizedSample};
use sovra_core::media_playback::{AudioPlaybackDevice, PlaybackControl, PlaybackProgress};
use sovra_core::projects::MAX_RECORDING_BYTES;

use crate::NativeAudio;

const MIN_SAMPLE_RATE: u32 = 8_000;
const MAX_SAMPLE_RATE: u32 = 192_000;
const MAX_CHANNELS: u16 = 2;
const READ_CHUNK_FRAMES: usize = 2_048;
const BUFFER_TARGET_FRAMES: usize = 24_000;
const PROGRESS_INTERVAL: Duration = Duration::from_millis(200);
const POLL_INTERVAL: Duration = Duration::from_millis(20);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WavFormat {
    I16,
    I24,
    I32,
    F32,
}

impl WavFormat {
    fn from_spec(spec: hound::WavSpec) -> Result<Self, String> {
        if !(MIN_SAMPLE_RATE..=MAX_SAMPLE_RATE).contains(&spec.sample_rate) {
            return Err("This audio file's sample rate is not supported for playback.".into());
        }
        if spec.channels == 0 || spec.channels > MAX_CHANNELS {
            return Err("Only mono and stereo audio files can be played here.".into());
        }
        match (spec.sample_format, spec.bits_per_sample) {
            (hound::SampleFormat::Int, 16) => Ok(Self::I16),
            (hound::SampleFormat::Int, 24) => Ok(Self::I24),
            (hound::SampleFormat::Int, 32) => Ok(Self::I32),
            (hound::SampleFormat::Float, 32) => Ok(Self::F32),
            _ => Err("This audio file's sample format is not supported for playback.".into()),
        }
    }
}

/// Validates and reads a WAV header without loading audio samples into memory.
pub(crate) fn read_wav_duration_ms(path: &Path) -> Option<u64> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_RECORDING_BYTES {
        return None;
    }
    let reader = hound::WavReader::open(path).ok()?;
    let spec = reader.spec();
    WavFormat::from_spec(spec).ok()?;
    let frames = u64::from(reader.duration());
    frames
        .checked_mul(1_000)
        .map(|ms| ms / u64::from(spec.sample_rate))
}

struct WavStreamReader {
    reader: hound::WavReader<BufReader<File>>,
    format: WavFormat,
    sample_rate: u32,
    channels: u16,
    total_frames: u64,
    position_frames: u64,
}

impl WavStreamReader {
    fn open(path: &Path) -> Result<Self, String> {
        let meta = std::fs::metadata(path)
            .map_err(|_| "This audio file could not be found.".to_owned())?;
        if !meta.is_file() {
            return Err("This audio file is not a regular file.".into());
        }
        if meta.len() > MAX_RECORDING_BYTES {
            return Err("This audio file is too large to play here.".into());
        }
        let file =
            File::open(path).map_err(|_| "This audio file could not be opened.".to_owned())?;
        let reader = hound::WavReader::new(BufReader::new(file))
            .map_err(|_| "This audio file could not be read as a WAV recording.".to_owned())?;
        let spec = reader.spec();
        let format = WavFormat::from_spec(spec)?;
        let total_frames = u64::from(reader.duration());
        Ok(Self {
            reader,
            format,
            sample_rate: spec.sample_rate,
            channels: spec.channels,
            total_frames,
            position_frames: 0,
        })
    }

    fn duration_ms(&self) -> u64 {
        self.total_frames.saturating_mul(1_000) / u64::from(self.sample_rate)
    }

    fn seek_ms(&mut self, position_ms: u64) -> Result<u64, String> {
        let target_frame = position_ms.saturating_mul(u64::from(self.sample_rate)) / 1_000;
        let clamped = target_frame.min(self.total_frames);
        let seek_pos = u32::try_from(clamped)
            .map_err(|_| "This playback position is out of range.".to_owned())?;
        self.reader
            .seek(seek_pos)
            .map_err(|_| "Could not seek inside this audio file.".to_owned())?;
        self.position_frames = clamped;
        Ok(clamped)
    }

    fn read_frames(
        &mut self,
        max_frames: usize,
        out: &mut Vec<(f32, f32)>,
    ) -> Result<usize, String> {
        out.clear();
        if self.position_frames >= self.total_frames || max_frames == 0 {
            return Ok(0);
        }
        let channels = usize::from(self.channels);
        let sample_limit = max_frames.saturating_mul(channels);
        let mut raw = Vec::with_capacity(sample_limit);
        match self.format {
            WavFormat::I16 => {
                for sample in self.reader.samples::<i16>().take(sample_limit) {
                    let s = sample.map_err(|_| "Could not decode audio samples.".to_owned())?;
                    raw.push(f32::from_sample(s));
                }
            }
            WavFormat::I24 => {
                for sample in self.reader.samples::<i32>().take(sample_limit) {
                    let s = sample.map_err(|_| "Could not decode audio samples.".to_owned())?;
                    // hound returns 24-bit signed PCM in the low 24 bits of i32.
                    let normalized = (f64::from(s) / 8_388_608.0).clamp(-1.0, 1.0);
                    #[expect(
                        clippy::cast_possible_truncation,
                        reason = "clamped normalized audio sample in [-1.0, 1.0]"
                    )]
                    raw.push(normalized as f32);
                }
            }
            WavFormat::I32 => {
                for sample in self.reader.samples::<i32>().take(sample_limit) {
                    let s = sample.map_err(|_| "Could not decode audio samples.".to_owned())?;
                    raw.push(f32::from_sample(s));
                }
            }
            WavFormat::F32 => {
                for sample in self.reader.samples::<f32>().take(sample_limit) {
                    let s = sample.map_err(|_| "Could not decode audio samples.".to_owned())?;
                    raw.push(if s.is_finite() {
                        s.clamp(-1.0, 1.0)
                    } else {
                        0.0
                    });
                }
            }
        }
        let frames_read = raw.len() / channels;
        for frame in raw.chunks_exact(channels) {
            if channels == 1 {
                out.push((frame[0], frame[0]));
            } else {
                out.push((frame[0], frame[1]));
            }
        }
        self.position_frames = self.position_frames.saturating_add(frames_read as u64);
        Ok(frames_read)
    }
}

/// Streaming linear resampler that maintains phase across bounded chunks.
struct ChunkResampler {
    from_rate: u64,
    to_rate: u64,
    /// Fractional offset into the current `prev`..`next` pair, scaled by `to_rate`.
    phase: u64,
    prev: Option<(f32, f32)>,
}

impl ChunkResampler {
    fn new(from_rate: u32, to_rate: u32) -> Self {
        Self {
            from_rate: u64::from(from_rate),
            to_rate: u64::from(to_rate),
            phase: 0,
            prev: None,
        }
    }

    fn reset(&mut self) {
        self.phase = 0;
        self.prev = None;
    }

    fn push_frames(&mut self, input: &[(f32, f32)], out: &mut Vec<(f32, f32)>) {
        if input.is_empty() {
            return;
        }
        if self.from_rate == self.to_rate {
            out.extend_from_slice(input);
            return;
        }
        let mut cursor = 0usize;
        if let Some(prev) = self.prev {
            let next = input[0];
            while self.phase < self.to_rate {
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::cast_precision_loss,
                    reason = "phase < to_rate and sample rates fit far below 2^52"
                )]
                let frac = (self.phase as f64 / self.to_rate as f64) as f32;
                let l = prev.0 + (next.0 - prev.0) * frac;
                let r = prev.1 + (next.1 - prev.1) * frac;
                out.push((l, r));
                self.phase = self.phase.saturating_add(self.from_rate);
            }
            self.phase = self.phase.saturating_sub(self.to_rate);
        }
        while cursor + 1 < input.len() {
            let a = input[cursor];
            let b = input[cursor + 1];
            while self.phase < self.to_rate {
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::cast_precision_loss,
                    reason = "phase < to_rate and sample rates fit far below 2^52"
                )]
                let frac = (self.phase as f64 / self.to_rate as f64) as f32;
                let l = a.0 + (b.0 - a.0) * frac;
                let r = a.1 + (b.1 - a.1) * frac;
                out.push((l, r));
                self.phase = self.phase.saturating_add(self.from_rate);
            }
            self.phase = self.phase.saturating_sub(self.to_rate);
            cursor += 1;
        }
        self.prev = input.last().copied();
    }

    fn flush(&mut self, out: &mut Vec<(f32, f32)>) {
        if self.from_rate != self.to_rate
            && let Some(last) = self.prev.take()
        {
            while self.phase < self.to_rate {
                out.push(last);
                self.phase = self.phase.saturating_add(self.from_rate);
            }
        }
        self.prev = None;
    }
}

struct SharedStreamState {
    queue: VecDeque<(f32, f32)>,
    eof: bool,
    out_frames_played: u64,
    base_source_frames: u64,
}

impl SharedStreamState {
    fn position_ms(&self, out_rate: u32, src_rate: u32, duration_ms: u64) -> u64 {
        let base_ms = self.base_source_frames.saturating_mul(1_000) / u64::from(src_rate);
        let played_ms = self.out_frames_played.saturating_mul(1_000) / u64::from(out_rate);
        base_ms.saturating_add(played_ms).min(duration_ms)
    }
}

fn build_streaming_output<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    shared: Arc<Mutex<SharedStreamState>>,
    paused: Arc<AtomicBool>,
    done: Arc<AtomicBool>,
    failed: Arc<AtomicBool>,
) -> Result<cpal::Stream, String> {
    let channels = usize::from(config.channels);
    device
        .build_output_stream(
            config,
            move |data: &mut [T], _| {
                if paused.load(Ordering::Relaxed) {
                    for sample in data.iter_mut() {
                        *sample = T::from_sample(0.0);
                    }
                    return;
                }
                let Ok(mut state) = shared.lock() else {
                    for sample in data.iter_mut() {
                        *sample = T::from_sample(0.0);
                    }
                    return;
                };
                for frame in data.chunks_mut(channels) {
                    if let Some((l, r)) = state.queue.pop_front() {
                        state.out_frames_played = state.out_frames_played.saturating_add(1);
                        if channels == 1 {
                            frame[0] = T::from_sample(f32::midpoint(l, r));
                        } else {
                            frame[0] = T::from_sample(l);
                            frame[1] = T::from_sample(r);
                            for extra in &mut frame[2..] {
                                *extra = T::from_sample(0.0);
                            }
                        }
                    } else {
                        for sample in frame.iter_mut() {
                            *sample = T::from_sample(0.0);
                        }
                        if state.eof {
                            done.store(true, Ordering::Relaxed);
                        }
                    }
                }
            },
            move |_| failed.store(true, Ordering::Relaxed),
            None,
        )
        .map_err(|error| format!("Speakers could not start: {error}"))
}

impl AudioPlaybackDevice for NativeAudio {
    fn wav_duration_ms(&self, path: &Path) -> Option<u64> {
        read_wav_duration_ms(path)
    }

    fn play_file(
        &self,
        path: &Path,
        controls: &Receiver<PlaybackControl>,
        progress: &mut (dyn FnMut(PlaybackProgress) + Send),
    ) -> Result<(), String> {
        let mut reader = WavStreamReader::open(path)?;
        let src_rate = reader.sample_rate;
        let duration_ms = reader.duration_ms();
        if reader.total_frames == 0 {
            progress(PlaybackProgress::Playing {
                position_ms: 0,
                duration_ms: 0,
            });
            return Ok(());
        }

        let device = cpal::default_host()
            .default_output_device()
            .ok_or_else(|| "No speakers are connected.".to_owned())?;
        let config = device
            .default_output_config()
            .map_err(|error| format!("Could not read speaker configuration: {error}"))?;
        let out_rate = config.sample_rate().0;
        if out_rate == 0 || out_rate > MAX_SAMPLE_RATE || config.channels() == 0 {
            return Err("This speaker's format is not supported.".into());
        }

        let shared = Arc::new(Mutex::new(SharedStreamState {
            queue: VecDeque::with_capacity(BUFFER_TARGET_FRAMES + READ_CHUNK_FRAMES),
            eof: false,
            out_frames_played: 0,
            base_source_frames: 0,
        }));
        let paused = Arc::new(AtomicBool::new(false));
        let done = Arc::new(AtomicBool::new(false));
        let failed = Arc::new(AtomicBool::new(false));

        let mut resampler = ChunkResampler::new(src_rate, out_rate);
        let mut read_buf = Vec::with_capacity(READ_CHUNK_FRAMES);
        let mut resampled_buf = Vec::with_capacity(READ_CHUNK_FRAMES * 2);

        // Pre-fill buffer before starting the audio stream.
        let mut eof = false;
        while !eof {
            let need = shared
                .lock()
                .is_ok_and(|s| s.queue.len() < BUFFER_TARGET_FRAMES);
            if !need {
                break;
            }
            let n = reader.read_frames(READ_CHUNK_FRAMES, &mut read_buf)?;
            resampled_buf.clear();
            if n == 0 {
                resampler.flush(&mut resampled_buf);
                eof = true;
            } else {
                resampler.push_frames(&read_buf, &mut resampled_buf);
            }
            if let Ok(mut state) = shared.lock() {
                state.queue.extend(resampled_buf.iter().copied());
                if eof {
                    state.eof = true;
                }
            }
        }

        let sample_format = config.sample_format();
        let stream_config = config.into();
        let stream = match sample_format {
            cpal::SampleFormat::F32 => build_streaming_output::<f32>(
                &device,
                &stream_config,
                shared.clone(),
                paused.clone(),
                done.clone(),
                failed.clone(),
            ),
            cpal::SampleFormat::I16 => build_streaming_output::<i16>(
                &device,
                &stream_config,
                shared.clone(),
                paused.clone(),
                done.clone(),
                failed.clone(),
            ),
            cpal::SampleFormat::U16 => build_streaming_output::<u16>(
                &device,
                &stream_config,
                shared.clone(),
                paused.clone(),
                done.clone(),
                failed.clone(),
            ),
            cpal::SampleFormat::I32 => build_streaming_output::<i32>(
                &device,
                &stream_config,
                shared.clone(),
                paused.clone(),
                done.clone(),
                failed.clone(),
            ),
            _ => return Err("This speaker's sample format is not supported.".into()),
        }?;

        stream
            .play()
            .map_err(|error| format!("Speakers could not start: {error}"))?;
        progress(PlaybackProgress::Playing {
            position_ms: 0,
            duration_ms,
        });
        let mut last_progress = Instant::now();

        loop {
            match controls.recv_timeout(POLL_INTERVAL) {
                Ok(PlaybackControl::Stop) | Err(RecvTimeoutError::Disconnected) => break,
                Ok(PlaybackControl::Pause) => {
                    paused.store(true, Ordering::Relaxed);
                    let pos = shared
                        .lock()
                        .map_or(0, |s| s.position_ms(out_rate, src_rate, duration_ms));
                    progress(PlaybackProgress::Paused {
                        position_ms: pos,
                        duration_ms,
                    });
                    last_progress = Instant::now();
                }
                Ok(PlaybackControl::Resume) => {
                    paused.store(false, Ordering::Relaxed);
                    let pos = shared
                        .lock()
                        .map_or(0, |s| s.position_ms(out_rate, src_rate, duration_ms));
                    progress(PlaybackProgress::Playing {
                        position_ms: pos,
                        duration_ms,
                    });
                    last_progress = Instant::now();
                }
                Ok(PlaybackControl::Seek { position_ms }) => {
                    let frame = reader.seek_ms(position_ms)?;
                    resampler.reset();
                    eof = false;
                    done.store(false, Ordering::Relaxed);
                    if let Ok(mut state) = shared.lock() {
                        state.queue.clear();
                        state.eof = false;
                        state.out_frames_played = 0;
                        state.base_source_frames = frame;
                    }
                    let pos = frame.saturating_mul(1_000) / u64::from(src_rate);
                    if paused.load(Ordering::Relaxed) {
                        progress(PlaybackProgress::Paused {
                            position_ms: pos.min(duration_ms),
                            duration_ms,
                        });
                    } else {
                        progress(PlaybackProgress::Playing {
                            position_ms: pos.min(duration_ms),
                            duration_ms,
                        });
                    }
                    last_progress = Instant::now();
                }
                Err(RecvTimeoutError::Timeout) => {}
            }

            if failed.load(Ordering::Relaxed) {
                return Err("The speakers disconnected.".into());
            }

            if !eof {
                let low = shared
                    .lock()
                    .is_ok_and(|s| s.queue.len() < BUFFER_TARGET_FRAMES);
                if low {
                    let n = reader.read_frames(READ_CHUNK_FRAMES, &mut read_buf)?;
                    resampled_buf.clear();
                    if n == 0 {
                        resampler.flush(&mut resampled_buf);
                        eof = true;
                    } else {
                        resampler.push_frames(&read_buf, &mut resampled_buf);
                    }
                    if let Ok(mut state) = shared.lock() {
                        state.queue.extend(resampled_buf.iter().copied());
                        if eof {
                            state.eof = true;
                        }
                    }
                }
            }

            if done.load(Ordering::Relaxed) {
                break;
            }

            if !paused.load(Ordering::Relaxed) && last_progress.elapsed() >= PROGRESS_INTERVAL {
                let pos = shared
                    .lock()
                    .map_or(0, |s| s.position_ms(out_rate, src_rate, duration_ms));
                progress(PlaybackProgress::Playing {
                    position_ms: pos,
                    duration_ms,
                });
                last_progress = Instant::now();
            }
        }

        drop(stream);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::AtomicU64;

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(label: &str) -> Self {
            static SEQ: AtomicU64 = AtomicU64::new(0);
            let n = SEQ.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "sovra-audio-playback-{label}-{}-{n}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn write_wav_i16(path: &Path, sample_rate: u32, channels: u16, frames: usize) {
        let spec = hound::WavSpec {
            channels,
            sample_rate,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(path, spec).unwrap();
        for i in 0..frames {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_precision_loss,
                reason = "synthetic test sine wave bounded to [-12000, 12000]"
            )]
            let sample = ((i as f32 * 0.05).sin() * 12_000.0) as i16;
            for _ in 0..channels {
                writer.write_sample(sample).unwrap();
            }
        }
        writer.finalize().unwrap();
    }

    fn write_wav_f32(path: &Path, sample_rate: u32, channels: u16, frames: usize) {
        let spec = hound::WavSpec {
            channels,
            sample_rate,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        let mut writer = hound::WavWriter::create(path, spec).unwrap();
        for i in 0..frames {
            #[expect(
                clippy::cast_precision_loss,
                reason = "synthetic test sine wave index fits in f32"
            )]
            let sample = (i as f32 * 0.02).sin() * 0.5;
            for _ in 0..channels {
                writer.write_sample(sample).unwrap();
            }
        }
        writer.finalize().unwrap();
    }

    #[test]
    fn wav_duration_reads_header_only_and_rejects_invalid_files() {
        let dir = TestDir::new("case");
        let wav16 = dir.path().join("mono16k.wav");
        write_wav_i16(&wav16, 16_000, 1, 32_000);
        assert_eq!(read_wav_duration_ms(&wav16), Some(2_000));

        let wav48 = dir.path().join("stereo48k.wav");
        write_wav_f32(&wav48, 48_000, 2, 72_000);
        assert_eq!(read_wav_duration_ms(&wav48), Some(1_500));

        let bad_rate = dir.path().join("bad_rate.wav");
        write_wav_i16(&bad_rate, 4_000, 1, 4_000);
        assert_eq!(read_wav_duration_ms(&bad_rate), None);

        let bad_ch = dir.path().join("bad_ch.wav");
        write_wav_i16(&bad_ch, 16_000, 3, 16_000);
        assert_eq!(read_wav_duration_ms(&bad_ch), None);

        let garbage = dir.path().join("garbage.wav");
        std::fs::write(&garbage, b"not a wav file").unwrap();
        assert_eq!(read_wav_duration_ms(&garbage), None);
    }

    #[test]
    fn streaming_reader_reads_chunks_and_seeks_safely() {
        let dir = TestDir::new("case");
        let path = dir.path().join("test.wav");
        write_wav_i16(&path, 16_000, 2, 16_000);
        let mut reader = WavStreamReader::open(&path).unwrap();
        assert_eq!(reader.duration_ms(), 1_000);

        let mut buf = Vec::new();
        let n = reader.read_frames(1_000, &mut buf).unwrap();
        assert_eq!(n, 1_000);
        assert_eq!(buf.len(), 1_000);

        // Seek near end clamps past EOF cleanly.
        let frame = reader.seek_ms(999_999).unwrap();
        assert_eq!(frame, 16_000);
        let n = reader.read_frames(100, &mut buf).unwrap();
        assert_eq!(n, 0);

        // Seek to middle and read remaining frames.
        let frame = reader.seek_ms(500).unwrap();
        assert_eq!(frame, 8_000);
        let n = reader.read_frames(500, &mut buf).unwrap();
        assert_eq!(n, 500);
    }

    #[test]
    fn supports_24bit_and_32bit_int_wav_formats() {
        let dir = TestDir::new("case");
        let p24 = dir.path().join("int24.wav");
        let spec24 = hound::WavSpec {
            channels: 1,
            sample_rate: 44_100,
            bits_per_sample: 24,
            sample_format: hound::SampleFormat::Int,
        };
        let mut w24 = hound::WavWriter::create(&p24, spec24).unwrap();
        for i in 0..4_410i32 {
            w24.write_sample(i * 100).unwrap();
        }
        w24.finalize().unwrap();
        let mut r24 = WavStreamReader::open(&p24).unwrap();
        assert_eq!(r24.duration_ms(), 100);
        let mut buf = Vec::new();
        assert_eq!(r24.read_frames(100, &mut buf).unwrap(), 100);
        assert!(
            buf.iter()
                .all(|(l, r)| l.is_finite() && (l - r).abs() < f32::EPSILON)
        );

        let p32 = dir.path().join("int32.wav");
        let spec32 = hound::WavSpec {
            channels: 1,
            sample_rate: 8_000,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Int,
        };
        let mut w32 = hound::WavWriter::create(&p32, spec32).unwrap();
        for _ in 0..800 {
            w32.write_sample(i32::MAX / 2).unwrap();
        }
        w32.finalize().unwrap();
        let mut r32 = WavStreamReader::open(&p32).unwrap();
        assert_eq!(r32.duration_ms(), 100);
        assert_eq!(r32.read_frames(10, &mut buf).unwrap(), 10);
        assert!((buf[0].0 - 0.5).abs() < 0.01);
    }

    #[test]
    fn chunk_resampler_preserves_continuity_and_flushes() {
        let mut resampler = ChunkResampler::new(16_000, 48_000);
        let input: Vec<(f32, f32)> = vec![(0.25, -0.25); 100];
        let mut out = Vec::new();
        resampler.push_frames(&input[..50], &mut out);
        resampler.push_frames(&input[50..], &mut out);
        resampler.flush(&mut out);
        assert!(out.len() >= 295 && out.len() <= 305, "len={}", out.len());
        assert!(
            out.iter()
                .all(|(l, r)| (*l - 0.25).abs() < 1e-4 && (*r + 0.25).abs() < 1e-4)
        );
    }
}
