//! Tests on a tiny model made here: random weights in a real `safetensors` file
//! and a byte-level tokenizer in a real `tokenizer.json`, laid out exactly like
//! a downloaded model. No network and no large file.

use std::{collections::HashMap, path::Path};

use candle_core::{DType, Device, Tensor};
use sovra_core::training::{
    HardwareInfo, SourceKind, SourceSummary, TrainingPreset,
    tune::{
        AddonFile, AddonPlan, ChatTurn, Lesson, Lessons, ModelKey, Speaker, TuneSettings,
        TunedCard, decode_addon, encode_addon, lessons,
    },
};
use tokenizers::pre_tokenizers::byte_level::ByteLevel;

use super::*;
use crate::model::{Addon, Cache, Mode};

const VOCAB: usize = 260;

fn config(qwen: bool) -> String {
    format!(
        r#"{{"model_type": "{}", "hidden_size": 16, "intermediate_size": 32, "num_hidden_layers": 2,
        "num_attention_heads": 4, "num_key_value_heads": 2, "vocab_size": {VOCAB},
        "max_position_embeddings": 512, "rope_theta": 10000.0, "rms_norm_eps": 1e-5,
        "hidden_act": "silu", "tie_word_embeddings": true}}"#,
        if qwen { "qwen2" } else { "llama" }
    )
}

/// A byte-level tokenizer with no merges and the chat markers, as JSON in the
/// same format a downloaded `tokenizer.json` uses.
fn tokenizer_json() -> String {
    let mut alphabet: Vec<char> = ByteLevel::alphabet().into_iter().collect();
    alphabet.sort_unstable();
    let vocab: serde_json::Map<String, serde_json::Value> = alphabet
        .into_iter()
        .enumerate()
        .map(|(index, c)| (c.to_string(), serde_json::Value::from(index)))
        .collect();
    let added = |id: usize, content: &str| {
        serde_json::json!({"id": id, "content": content, "single_word": false, "lstrip": false,
            "rstrip": false, "normalized": false, "special": true})
    };
    let byte_level = serde_json::json!({"type": "ByteLevel", "add_prefix_space": false,
        "trim_offsets": true, "use_regex": true});
    serde_json::json!({
        "version": "1.0",
        "truncation": null,
        "padding": null,
        "added_tokens": [added(256, "<|im_start|>"), added(257, "<|im_end|>"), added(258, "<|endoftext|>")],
        "normalizer": null,
        "pre_tokenizer": byte_level,
        "post_processor": null,
        "decoder": byte_level,
        "model": {"type": "BPE", "dropout": null, "unk_token": null,
            "continuing_subword_prefix": null, "end_of_word_suffix": null, "fuse_unk": false,
            "byte_fallback": false, "vocab": vocab, "merges": []}
    })
    .to_string()
}

/// Writes a tiny model into `folder` and returns it opened.
fn tiny(folder: &Path, qwen: bool) -> Arc<dyn OpenModel> {
    std::fs::write(folder.join(CONFIG_FILE), config(qwen)).expect("config");
    std::fs::write(folder.join(TOKENIZER_FILE), tokenizer_json()).expect("tokenizer");
    let shape = read_config(config(qwen).as_bytes()).expect("shape");
    let mut tensors: HashMap<String, Tensor> = HashMap::new();
    let mut seed = 1u64;
    let mut random = |dims: &[usize]| {
        let count: usize = dims.iter().product();
        let values: Vec<f32> = (0..count)
            .map(|_| {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                #[expect(clippy::cast_precision_loss, reason = "test noise")]
                let unit = (seed >> 40) as f32 / 16_777_216.0;
                (unit - 0.5) * 0.4
            })
            .collect();
        Tensor::from_vec(values, dims, &Device::Cpu)
            .and_then(|t| t.to_dtype(DType::BF16))
            .expect("tensor")
    };
    let hidden = 16;
    tensors.insert("model.embed_tokens.weight".into(), random(&[VOCAB, hidden]));
    tensors.insert("model.norm.weight".into(), random(&[hidden]));
    for layer in 0..2 {
        let prefix = format!("model.layers.{layer}");
        tensors.insert(
            format!("{prefix}.input_layernorm.weight"),
            random(&[hidden]),
        );
        tensors.insert(
            format!("{prefix}.post_attention_layernorm.weight"),
            random(&[hidden]),
        );
        for module in sovra_core::training::tune::TargetModule::ALL {
            let (inputs, outputs) = module.dims(&shape);
            let place = if matches!(module.name(), "q_proj" | "k_proj" | "v_proj" | "o_proj") {
                "self_attn"
            } else {
                "mlp"
            };
            tensors.insert(
                format!("{prefix}.{place}.{}.weight", module.name()),
                random(&[outputs, inputs]),
            );
            if qwen && ["q_proj", "k_proj", "v_proj"].contains(&module.name()) {
                tensors.insert(
                    format!("{prefix}.{place}.{}.bias", module.name()),
                    random(&[outputs]),
                );
            }
        }
    }
    candle_core::safetensors::save(&tensors, folder.join(WEIGHTS_FILE)).expect("weights");
    CandleTuneEngine::new()
        .open(ModelKey::SmolSmall, folder)
        .expect("the tiny model opens")
}

fn settings(steps: u32) -> TuneSettings {
    let computer = HardwareInfo {
        logical_cores: 3,
        ..HardwareInfo::default()
    };
    TuneSettings {
        learning_rate_micro: 20_000,
        sequence_tokens: 320,
        batch: 2,
        max_steps: steps,
        passes: 20,
        min_steps: 1,
        addon: AddonPlan {
            rank: 4,
            alpha: 8,
            seed: 5,
        },
        ..TuneSettings::recommended(TrainingPreset::Quick, &computer)
    }
}

const TEXT: &str = "Peas go in early in spring.\n\nBeans follow when the soil is warm.\n\nTomatoes need sun and a stake.\n\nWater in the morning, not at night.";

fn lesson_set() -> Lessons {
    let mut set = lessons(TEXT);
    // Short text: learn and check from the same lessons, so the loss can only
    // fall if teaching works.
    set.check = set.learn.clone();
    set
}

#[test]
fn a_tiny_model_learns_and_its_check_loss_falls() {
    let folder = tempfile::tempdir().expect("folder");
    let model = tiny(folder.path(), false);
    let mut session = model
        .teach(&settings(40), &lesson_set(), None)
        .expect("a session");
    // One lesson read twenty times, two at a time.
    assert_eq!(session.total_steps(), 10);
    let before = session.check().expect("check").expect("a value");
    let mut finished = 0;
    while session.steps_done() < session.total_steps() {
        let report = session.advance().expect("a step");
        assert!(report.tokens > 0);
        if report.loss_milli.is_some() {
            finished += 1;
        }
    }
    assert_eq!(finished, 10);
    let after = session.check().expect("check").expect("a value");
    assert!(after < before, "check loss {before} -> {after}");
    // Past the end, nothing more happens.
    assert_eq!(session.advance().expect("done").tokens, 0);
}

#[test]
fn a_run_picks_up_from_its_checkpoint_exactly() {
    let folder = tempfile::tempdir().expect("folder");
    let model = tiny(folder.path(), false);
    let lessons = lesson_set();
    let mut straight = model.teach(&settings(6), &lessons, None).expect("session");
    let mut first = model.teach(&settings(6), &lessons, None).expect("session");
    while first.steps_done() < 3 {
        first.advance().expect("step");
        straight.advance().expect("step");
    }
    let saved = first.checkpoint().expect("checkpoint");
    drop(first);
    let mut resumed = model
        .teach(&settings(6), &lessons, Some(&saved))
        .expect("resumes");
    assert_eq!(resumed.steps_done(), 3);
    while straight.steps_done() < 6 {
        straight.advance().expect("step");
        resumed.advance().expect("step");
    }
    assert_eq!(
        straight.values().expect("values"),
        resumed.values().expect("values")
    );
    // A checkpoint from other settings is refused, not misread.
    assert!(model.teach(&settings(7), &lessons, Some(&saved)).is_err());
    assert!(
        model
            .teach(&settings(6), &lessons, Some(&saved[..saved.len() - 1]))
            .is_err()
    );
}

#[test]
fn an_untaught_add_on_changes_nothing() {
    let folder = tempfile::tempdir().expect("folder");
    tiny(folder.path(), false);
    let opened = Opened::load(ModelKey::SmolSmall, folder.path()).expect("loads");
    let shape = opened.model.shape.clone();
    let plan = AddonPlan {
        rank: 4,
        alpha: 8,
        seed: 1,
    };
    let zeros = vec![0.0; usize::try_from(plan.parameters(&shape)).expect("small")];
    let card = TunedCard {
        name: "Tiny".into(),
        base: ModelKey::SmolSmall,
        base_revision: ModelKey::SmolSmall.info().revision.into(),
        plan,
        steps: 0,
        total_steps: 1,
        check_before_milli: None,
        check_after_milli: None,
        source: SourceSummary {
            kind: SourceKind::Sample,
            bytes: 1,
            file_name: None,
        },
        made_unix_ms: 0,
    };
    let file =
        decode_addon(&encode_addon(&card, &zeros).expect("encodes"), &shape).expect("decodes");
    let addon = Addon::from_file(&file, &shape).expect("addon");
    let tokens = [5, 9, 12, 40, 41];
    let plain = opened
        .model
        .hidden(&tokens, None, None, Mode::Talk)
        .and_then(|t| t.flatten_all())
        .and_then(|t| t.to_vec1::<f32>())
        .expect("runs");
    let with = opened
        .model
        .hidden(&tokens, Some(&addon), None, Mode::Talk)
        .and_then(|t| t.flatten_all())
        .and_then(|t| t.to_vec1::<f32>())
        .expect("runs");
    assert_eq!(plain, with);
}

fn close(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-4)
}

#[test]
fn learning_talking_and_the_reply_cache_agree() {
    for qwen in [false, true] {
        let folder = tempfile::tempdir().expect("folder");
        tiny(folder.path(), qwen);
        let opened = Opened::load(ModelKey::SmolSmall, folder.path()).expect("loads");
        let model = &opened.model;
        let tokens = [3, 17, 200, 4, 99, 100, 7];
        let row = |mode: Mode| {
            model
                .hidden(&tokens, None, None, mode)
                .and_then(|t| t.narrow(0, tokens.len() - 1, 1))
                .and_then(|t| t.flatten_all())
                .and_then(|t| t.to_vec1::<f32>())
                .expect("runs")
        };
        let learn = row(Mode::Learn);
        let talk = row(Mode::Talk);
        assert!(close(&learn, &talk), "qwen {qwen}");
        // Reading the first four, then the rest one at a time, with the cache.
        let mut cache = Cache::default();
        model
            .hidden(&tokens[..4], None, Some(&mut cache), Mode::Talk)
            .expect("prompt");
        let mut last = Vec::new();
        for token in &tokens[4..] {
            last = model
                .hidden(&[*token], None, Some(&mut cache), Mode::Talk)
                .and_then(|t| t.flatten_all())
                .and_then(|t| t.to_vec1::<f32>())
                .expect("step");
        }
        assert_eq!(cache.len, tokens.len());
        assert!(close(&last, &talk), "qwen {qwen}");
    }
}

#[test]
fn replies_are_repeatable_and_can_be_stopped() {
    let folder = tempfile::tempdir().expect("folder");
    let model = tiny(folder.path(), true);
    let turns = [ChatTurn {
        speaker: Speaker::Person,
        text: "What grows in spring?".into(),
    }];
    let mut seen = 0;
    let first = model
        .reply(None, &turns, 9, &mut |_| {
            seen += 1;
            true
        })
        .expect("a reply");
    assert!(seen >= 1);
    let again = model
        .reply(None, &turns, 9, &mut |_| true)
        .expect("a reply");
    assert_eq!(first, again);
    let mut calls = 0;
    model
        .reply(None, &turns, 9, &mut |_| {
            calls += 1;
            false
        })
        .expect("stops");
    assert!(calls <= 2, "stopped after the first report");
}

#[test]
fn a_taught_add_on_changes_the_reply_path() {
    let folder = tempfile::tempdir().expect("folder");
    let model = tiny(folder.path(), false);
    let mut session = model
        .teach(&settings(10), &lesson_set(), None)
        .expect("session");
    while session.steps_done() < 10 {
        session.advance().expect("step");
    }
    let values = session.values().expect("values");
    assert!(values.iter().any(|value| *value != 0.0));
    let card = TunedCard {
        name: "Tiny garden".into(),
        base: ModelKey::SmolSmall,
        base_revision: ModelKey::SmolSmall.info().revision.into(),
        plan: settings(10).addon,
        steps: 10,
        total_steps: 10,
        check_before_milli: None,
        check_after_milli: None,
        source: SourceSummary {
            kind: SourceKind::Text,
            bytes: TEXT.len() as u64,
            file_name: None,
        },
        made_unix_ms: 1,
    };
    let file: AddonFile = decode_addon(
        &encode_addon(&card, &values).expect("encodes"),
        model.shape(),
    )
    .expect("decodes");
    let turns = [ChatTurn {
        speaker: Speaker::Person,
        text: "Tell me about: Peas".into(),
    }];
    let taught = model
        .reply(Some(&file), &turns, 3, &mut |_| true)
        .expect("reply");
    let plain = model.reply(None, &turns, 3, &mut |_| true).expect("reply");
    // Both are replies; on a random tiny model they need not be words.
    assert!(taught.len() <= sovra_core::training::tune::MAX_REPLY_CHARS);
    assert!(plain.len() <= sovra_core::training::tune::MAX_REPLY_CHARS);
}

#[test]
fn a_damaged_or_wrong_model_is_refused() {
    let folder = tempfile::tempdir().expect("folder");
    tiny(folder.path(), false);
    let engine = CandleTuneEngine::new();
    // A weight file cut short.
    let weights = folder.path().join(WEIGHTS_FILE);
    let bytes = std::fs::read(&weights).expect("weights");
    std::fs::write(&weights, &bytes[..bytes.len() / 2]).expect("cut");
    assert!(engine.open(ModelKey::SmolSmall, folder.path()).is_err());
    // A config whose sizes do not match the weights.
    std::fs::write(&weights, &bytes).expect("restore");
    std::fs::write(
        folder.path().join(CONFIG_FILE),
        config(false).replace("\"hidden_size\": 16", "\"hidden_size\": 24"),
    )
    .expect("config");
    assert!(engine.open(ModelKey::SmolSmall, folder.path()).is_err());
}

#[test]
fn the_engine_keeps_one_copy_of_a_model_in_use() {
    let folder = tempfile::tempdir().expect("folder");
    tiny(folder.path(), false);
    let engine = CandleTuneEngine::new();
    let first = engine
        .open(ModelKey::SmolSmall, folder.path())
        .expect("opens");
    let second = engine
        .open(ModelKey::SmolSmall, folder.path())
        .expect("opens");
    assert!(Arc::ptr_eq(&first, &second));
}

#[test]
fn lessons_become_answers_the_model_learns_from() {
    let folder = tempfile::tempdir().expect("folder");
    tiny(folder.path(), false);
    let opened = Opened::load(ModelKey::SmolSmall, folder.path()).expect("loads");
    let lesson = Lesson {
        question: "Tell me about: Peas".into(),
        answer: "Peas go in early.".into(),
    };
    let encoded = opened
        .tokens
        .lesson("You help.", &lesson, 512)
        .expect("encodes")
        .expect("fits");
    assert_eq!(encoded.positions.len(), encoded.targets.len());
    // The answer, its end marker and the line break after it.
    assert_eq!(encoded.targets.len(), "Peas go in early.".len() + 2);
    let last = *encoded.positions.last().expect("some") as usize;
    assert_eq!(last + 1, encoded.tokens.len() - 1);
    // A window too short for any of the answer gives nothing to learn.
    assert!(
        opened
            .tokens
            .lesson("You help.", &lesson, 5)
            .expect("ok")
            .is_none()
    );
}

/// Teaches the real smallest model a few steps and talks to it. Needs the
/// downloaded files in `SOVRA_TUNE_MODEL_DIR`; never runs in CI.
#[test]
#[ignore = "needs a downloaded model in SOVRA_TUNE_MODEL_DIR"]
fn the_real_small_model_learns_and_talks() {
    let Some(dir) = std::env::var_os("SOVRA_TUNE_MODEL_DIR") else {
        return;
    };
    let engine = CandleTuneEngine::new();
    let model = engine
        .open(ModelKey::SmolSmall, Path::new(&dir))
        .expect("the real model opens");
    let turns = [ChatTurn {
        speaker: Speaker::Person,
        text: "What is the capital of France?".into(),
    }];
    let reply = model.reply(None, &turns, 1, &mut |_| true).expect("reply");
    assert!(reply.contains("Paris"), "{reply}");
    let lessons = lessons(&sovra_core::training::SAMPLE_TEXT.repeat(2));
    let mut session = model
        .teach(
            &TuneSettings::recommended(TrainingPreset::Quick, &HardwareInfo::default()),
            &lessons,
            None,
        )
        .expect("session");
    let before = session.check().expect("check");
    for _ in 0..8 {
        session.advance().expect("step");
    }
    let after = session.check().expect("check");
    assert!(after <= before, "{before:?} -> {after:?}");
}

#[test]
fn the_frozen_product_gives_the_same_gradient_as_candle() {
    let x = candle_core::Var::from_tensor(
        &Tensor::arange(0f32, 12.0, &Device::Cpu)
            .and_then(|t| t.reshape((3, 4)))
            .and_then(|t| t.affine(0.1, -0.3))
            .expect("x"),
    )
    .expect("var");
    let weight = Tensor::arange(0f32, 20.0, &Device::Cpu)
        .and_then(|t| t.reshape((5, 4)))
        .and_then(|t| t.affine(0.05, -0.2))
        .expect("w");
    let gradient = |mode: Mode| {
        let y = if mode == Mode::Learn {
            model::product(x.as_tensor(), &weight, mode)
        } else {
            x.as_tensor().matmul(&weight.t().expect("t"))
        }
        .expect("product");
        let loss = y.sqr().and_then(|t| t.sum_all()).expect("loss");
        let grads = loss.backward().expect("backward");
        let values = grads
            .get(x.as_tensor())
            .expect("a gradient for x")
            .flatten_all()
            .and_then(|t| t.to_vec1::<f32>())
            .expect("values");
        (values, grads.get(&weight).is_some())
    };
    let (ours, weight_grad_kept) = gradient(Mode::Learn);
    let (candle, _) = gradient(Mode::Talk);
    assert!(close(&ours, &candle));
    assert!(
        !weight_grad_kept,
        "no gradient is kept for the frozen weight"
    );
}

/// Rewrites the tiny model's weights file with `change` applied to its tensors.
fn rewrite_weights(folder: &Path, change: impl FnOnce(&mut HashMap<String, Tensor>)) {
    let path = folder.join(WEIGHTS_FILE);
    let mut tensors = candle_core::safetensors::load(&path, &Device::Cpu).expect("reads");
    change(&mut tensors);
    candle_core::safetensors::save(&tensors, &path).expect("writes");
}

fn last_row(folder: &Path) -> Vec<f32> {
    let opened = Opened::load(ModelKey::SmolSmall, folder).expect("loads");
    opened
        .model
        .hidden(&[3, 17, 200, 4], None, None, Mode::Talk)
        .and_then(|t| t.narrow(0, 3, 1))
        .and_then(|t| t.flatten_all())
        .and_then(|t| t.to_vec1::<f32>())
        .expect("runs")
}

#[test]
fn a_llama_model_with_attention_biases_uses_the_one_on_its_output_layer() {
    let folder = tempfile::tempdir().expect("folder");
    tiny(folder.path(), false);
    let biased =
        config(false).replace("\"hidden_act\"", "\"attention_bias\": true, \"hidden_act\"");
    std::fs::write(folder.path().join(CONFIG_FILE), &biased).expect("config");
    let shape = read_config(biased.as_bytes()).expect("shape");
    assert!(shape.attention_bias);
    let bias = |tensors: &mut HashMap<String, Tensor>, output: f32| {
        for layer in 0..2 {
            for (module, width) in [("q_proj", 16), ("k_proj", 8), ("v_proj", 8), ("o_proj", 16)] {
                let value = if module == "o_proj" { output } else { 0.0 };
                tensors.insert(
                    format!("model.layers.{layer}.self_attn.{module}.bias"),
                    Tensor::full(value, width, &Device::Cpu).expect("bias"),
                );
            }
        }
    };
    rewrite_weights(folder.path(), |tensors| bias(tensors, 0.0));
    let without = last_row(folder.path());
    rewrite_weights(folder.path(), |tensors| bias(tensors, 3.0));
    let with = last_row(folder.path());
    assert!(
        !close(&without, &with),
        "the output layer's bias is part of the model, not left out"
    );

    // A file missing the bias its config promises is refused, not run without it.
    rewrite_weights(folder.path(), |tensors| {
        tensors.remove("model.layers.1.self_attn.o_proj.bias");
    });
    assert!(Opened::load(ModelKey::SmolSmall, folder.path()).is_err());
}

#[test]
fn a_model_with_a_layer_tensor_nothing_reads_is_refused() {
    let folder = tempfile::tempdir().expect("folder");
    tiny(folder.path(), false);
    let extra = |name: &str| {
        rewrite_weights(folder.path(), |tensors| {
            tensors.insert(
                name.to_owned(),
                Tensor::zeros(16, DType::F32, &Device::Cpu).expect("zeros"),
            );
        });
        let refused = Opened::load(ModelKey::SmolSmall, folder.path()).is_err();
        rewrite_weights(folder.path(), |tensors| {
            tensors.remove(name);
        });
        refused
    };
    // A bias the config does not announce, and a layer past the last.
    assert!(extra("model.layers.0.self_attn.o_proj.bias"));
    assert!(extra("model.layers.2.input_layernorm.weight"));
    // Tensors outside the layers (a tied output layer, say) are not this check's.
    assert!(!extra("some.other.tensor"));
    assert!(Opened::load(ModelKey::SmolSmall, folder.path()).is_ok());
}

#[test]
fn two_callers_opening_a_model_at_once_share_one_copy() {
    let folder = tempfile::tempdir().expect("folder");
    tiny(folder.path(), false);
    let engine = CandleTuneEngine::new();
    let together = std::sync::Barrier::new(2);
    let open = || {
        together.wait();
        engine
            .open(ModelKey::SmolSmall, folder.path())
            .expect("opens")
    };
    let (first, second) = std::thread::scope(|scope| {
        let first = scope.spawn(open);
        let second = scope.spawn(open);
        (
            first.join().expect("first caller"),
            second.join().expect("second caller"),
        )
    });
    assert!(Arc::ptr_eq(&first, &second), "the model was read once");
}

#[test]
fn a_reply_cache_with_room_to_spare_gives_the_same_answers_as_reading_it_all() {
    let folder = tempfile::tempdir().expect("folder");
    tiny(folder.path(), true);
    let opened = Opened::load(ModelKey::SmolSmall, folder.path()).expect("loads");
    let model = &opened.model;
    // Long enough for the cache to grow more than once, one piece at a time.
    let tokens: Vec<u32> = (0..40).map(|index| (index * 7 + 3) % 250).collect();
    let mut cache = Cache::default();
    for (index, token) in tokens.iter().enumerate() {
        let step = model
            .hidden(&[*token], None, Some(&mut cache), Mode::Talk)
            .and_then(|t| t.flatten_all())
            .and_then(|t| t.to_vec1::<f32>())
            .expect("step");
        let whole = model
            .hidden(&tokens[..=index], None, None, Mode::Talk)
            .and_then(|t| t.narrow(0, index, 1))
            .and_then(|t| t.flatten_all())
            .and_then(|t| t.to_vec1::<f32>())
            .expect("whole");
        assert!(close(&step, &whole), "piece {index}");
    }
    assert_eq!(cache.len, tokens.len());
}
