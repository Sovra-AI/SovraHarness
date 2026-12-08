//! Measures teaching and talking to a real downloaded model on this computer,
//! through the same port the app uses.
//!
//! ```text
//! cargo run --release -p sovra-tune --example tune_benchmark -- <model folder> [model] [steps] [threads]
//! ```
//!
//! `model` is `smollm2-135m-instruct` (default), `smollm2-360m-instruct` or
//! `qwen2.5-0.5b-instruct`; the folder holds that model's `config.json`,
//! `tokenizer.json` and `model.safetensors`. `threads` is 0 for Sovra's own
//! choice (every thread but one). Always build with `--release`.

use std::io::Write as _;
use std::path::Path;
use std::time::Instant;

use sovra_core::training::tune::{
    ChatTurn, ModelKey, Speaker, TuneEngine as _, TuneSettings, lessons,
};
use sovra_core::training::{HardwareInfo, SAMPLE_TEXT, TrainingPreset};
use sovra_tune::CandleTuneEngine;

type Failure = Box<dyn std::error::Error>;

fn main() -> Result<(), Failure> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let folder = args.first().ok_or("give the model folder")?;
    let key = args
        .get(1)
        .map_or(Some(ModelKey::SmolSmall), |slug| ModelKey::from_slug(slug))
        .ok_or("unknown model")?;
    let steps: u32 = args.get(2).map_or(Ok(4), |text| text.parse())?;
    let threads: u16 = args.get(3).map_or(Ok(0), |text| text.parse())?;
    let mut out = std::io::stdout().lock();

    let started = Instant::now();
    let model = CandleTuneEngine::new().open(key, Path::new(folder))?;
    writeln!(out, "opened {} in {:?}", key.slug(), started.elapsed())?;

    let turns = [ChatTurn {
        speaker: Speaker::Person,
        text: "Give me three tips for a vegetable garden.".into(),
    }];
    let started = Instant::now();
    let mut pieces = 0u32;
    let reply = model.reply(None, &turns, 1, &mut |_| {
        pieces += 1;
        true
    })?;
    let elapsed = started.elapsed();
    writeln!(out, "reply in {elapsed:?}:\n{reply}\n")?;

    let logical = std::thread::available_parallelism().map_or(4, std::num::NonZero::get);
    let computer = HardwareInfo {
        logical_cores: u16::try_from(logical).unwrap_or(u16::MAX),
        ..HardwareInfo::default()
    };
    let mut settings = TuneSettings::recommended(TrainingPreset::Balanced, &computer);
    if threads > 0 {
        settings.threads = threads;
    }
    let lessons = lessons(&SAMPLE_TEXT.repeat(4));
    let mut session = model.teach(&settings, &lessons, None)?;
    let started = Instant::now();
    let before = session.check()?;
    writeln!(
        out,
        "check before: {before:?} (thousandths) in {:?}",
        started.elapsed()
    )?;
    let mut tokens = 0u64;
    let started = Instant::now();
    while session.steps_done() < steps.min(session.total_steps()) {
        let step = Instant::now();
        let report = session.advance()?;
        tokens += report.tokens;
        if let Some(loss) = report.loss_milli {
            writeln!(
                out,
                "step {} loss {loss} ({:?} for its last lesson)",
                session.steps_done(),
                step.elapsed()
            )?;
        }
    }
    let elapsed = started.elapsed();
    let per_step = elapsed / session.steps_done().max(1);
    #[expect(
        clippy::cast_precision_loss,
        reason = "a benchmark's token count is far inside f64"
    )]
    let rate = tokens as f64 / elapsed.as_secs_f64();
    writeln!(
        out,
        "{} steps with {} threads, batch {}: {per_step:?} a step, {rate:.0} pieces of text a second",
        session.steps_done(),
        settings.threads,
        settings.batch
    )?;
    let after = session.check()?;
    writeln!(out, "check after: {after:?}")?;
    Ok(())
}
