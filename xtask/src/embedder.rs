//! `cargo xtask fetch-embedder`: produce the search-helper model `sovra-embed`
//! compiles into the binary.
//!
//! Downloads a pinned Hugging Face revision of `minishlab/potion-retrieval-32M` (MIT),
//! verifies SHA-256, then writes `vocab.txt` (tokens in id order) and `embeddings.bin`
//! (rows quantised to int8 with a per-row f32 scale: 129 MB → 32 MB, cosine ≥ 0.999).
//! Idempotent: a stamp records which pins produced the current assets, so a checkout
//! downloads once. Changing a pin here means changing `sovra_embed::MODEL_ID` too.

use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context as _, bail, ensure};
use serde_json::Value;
use sha2::{Digest as _, Sha256};

const REPO: &str = "minishlab/potion-retrieval-32M";
const REVISION: &str = "6fc8051fab2a1e0ee76689cf08c853792ac285e7";
const TOKENIZER_SHA256: &str = "7d75cbc54318138807c401b0f0c9721117c628b39de8e8e0edb6cb17e0ee7d18";
const MODEL_SHA256: &str = "07609e5bd33aad37900b3fd62f4ec96f6daec88ca4d46b9d8b928bfababf6ea0";
const EXPECTED_DIM: usize = 512;
const STAMP: &str = "SOURCE";

/// For commands that still work without the model (`build`, `dev`, `run`, `ci`): a failed
/// download, say with no network, is reported and the build goes on without the
/// built-in search helper. `dist` uses [`fetch`], which stops instead.
pub(crate) fn fetch_or_warn(root: &Path) {
    if let Err(error) = fetch(root) {
        eprintln!(
            "xtask: warning: no built-in search helper in this build ({error:#}). \
             Run `cargo xtask fetch-embedder` when online."
        );
    }
}

pub(crate) fn fetch(root: &Path) -> anyhow::Result<()> {
    let assets = root.join("crates/sovra-embed/assets/model");
    let stamp = format!("{REPO}@{REVISION} {TOKENIZER_SHA256} {MODEL_SHA256}\n");
    if current(&assets, &stamp) {
        return Ok(());
    }
    let cache = root.join("target/embedder-download");
    fs::create_dir_all(&assets).context("create sovra-embed assets directory")?;
    // Keep the lock outside the download directory, which is removed on success.
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(assets.join("download.lock"))
        .context("open embedder download lock")?;
    lock.lock().context("lock embedder download")?;
    if current(&assets, &stamp) {
        return Ok(());
    }
    fs::create_dir_all(&cache).context("create embedder download cache")?;
    let tokenizer = download(&cache, "tokenizer.json", TOKENIZER_SHA256)?;
    let model = download(&cache, "model.safetensors", MODEL_SHA256)?;

    let vocab = vocab_lines(&fs::read(&tokenizer).context("read tokenizer.json")?)?;
    write_atomically(&assets.join("vocab.txt"), vocab.as_bytes())?;
    let table = quantise(&fs::read(&model).context("read model.safetensors")?)?;
    write_atomically(&assets.join("embeddings.bin"), &table)?;
    write_atomically(&assets.join(STAMP), stamp.as_bytes())?;
    println!(
        "fetch-embedder: wrote {} ({} MB)",
        assets.display(),
        table.len() >> 20
    );
    // The 129 MB download has been converted; the stamp makes the next run a no-op.
    let _ = fs::remove_dir_all(&cache);
    Ok(())
}

fn current(assets: &Path, stamp: &str) -> bool {
    fs::read_to_string(assets.join(STAMP)).is_ok_and(|found| found == stamp)
        && assets.join("vocab.txt").is_file()
        && assets.join("embeddings.bin").is_file()
}

/// Downloads `file` from the pinned revision unless a verified copy is cached.
fn download(cache: &Path, file: &str, sha256: &str) -> anyhow::Result<PathBuf> {
    let path = cache.join(file);
    if path.is_file() && digest(&path)? == sha256 {
        return Ok(path);
    }
    let url = format!("https://huggingface.co/{REPO}/resolve/{REVISION}/{file}");
    println!("fetch-embedder: downloading {url}");
    let partial = path.with_extension("partial");
    let status = Command::new("curl")
        .args([
            "--fail",
            "--location",
            "--retry",
            "3",
            // Without a network this gives up quickly, so `dev` is not held up.
            "--connect-timeout",
            "15",
            "--max-time",
            "900",
            "--silent",
            "--show-error",
            "--output",
        ])
        .arg(&partial)
        .arg(&url)
        .status()
        .context(
            "run curl (install curl or download the file manually into target/embedder-download)",
        )?;
    ensure!(status.success(), "curl failed for {url}: {status}");
    let found = digest(&partial)?;
    if found != sha256 {
        let _ = fs::remove_file(&partial);
        bail!("{file}: SHA-256 mismatch (expected {sha256}, got {found})");
    }
    fs::rename(&partial, &path).context("move verified download into place")?;
    Ok(path)
}

fn digest(path: &Path) -> anyhow::Result<String> {
    let mut file = fs::File::open(path).with_context(|| format!("open {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; 1 << 20];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .fold(String::with_capacity(64), |mut hex, byte| {
            use std::fmt::Write as _;
            // Writing into a String cannot fail.
            let _ = write!(hex, "{byte:02x}");
            hex
        }))
}

/// Tokens from the `WordPiece` vocabulary in `tokenizer.json`, one per line in id order.
fn vocab_lines(tokenizer: &[u8]) -> anyhow::Result<String> {
    let json: Value = serde_json::from_slice(tokenizer).context("parse tokenizer.json")?;
    ensure!(
        json["model"]["type"] == "WordPiece",
        "expected a WordPiece tokenizer"
    );
    let vocab = json["model"]["vocab"]
        .as_object()
        .context("tokenizer has no vocab")?;
    let mut tokens = vec![None; vocab.len()];
    for (token, id) in vocab {
        let id = usize::try_from(id.as_u64().context("non-integer token id")?)?;
        ensure!(!token.contains('\n'), "token {token:?} contains a newline");
        *tokens.get_mut(id).context("token ids are not dense")? = Some(token.as_str());
    }
    let tokens: Option<Vec<&str>> = tokens.into_iter().collect();
    let mut lines = tokens.context("token ids are not dense")?.join("\n");
    lines.push('\n');
    Ok(lines)
}

/// Converts the safetensors `embeddings` F32 matrix into the `SVE1` int8 table.
fn quantise(safetensors: &[u8]) -> anyhow::Result<Vec<u8>> {
    let header_len = usize::try_from(u64::from_le_bytes(
        safetensors
            .get(..8)
            .context("truncated safetensors")?
            .try_into()?,
    ))?;
    let header: Value = serde_json::from_slice(
        safetensors
            .get(8..8 + header_len)
            .context("truncated safetensors header")?,
    )?;
    let tensor = &header["embeddings"];
    ensure!(tensor["dtype"] == "F32", "expected F32 embeddings");
    let shape: Vec<usize> = serde_json::from_value(tensor["shape"].clone())?;
    let offsets: Vec<usize> = serde_json::from_value(tensor["data_offsets"].clone())?;
    let [rows, dim] = shape[..] else {
        bail!("embeddings are not 2-D")
    };
    ensure!(
        dim == EXPECTED_DIM,
        "expected {EXPECTED_DIM} dimensions, got {dim}"
    );
    let data = safetensors
        .get(8 + header_len + offsets[0]..8 + header_len + offsets[1])
        .context("embedding data out of bounds")?;
    ensure!(
        data.len() == rows * dim * 4,
        "embedding data has the wrong length"
    );

    let mut scales = Vec::with_capacity(rows * 4);
    let mut values = Vec::with_capacity(rows * dim);
    for row in data.chunks_exact(dim * 4) {
        let floats: Vec<f32> = row
            .as_chunks::<4>()
            .0
            .iter()
            .map(|bytes| f32::from_le_bytes(*bytes))
            .collect();
        let max = floats.iter().fold(0.0_f32, |max, v| max.max(v.abs()));
        let scale = if max > 0.0 { max / 127.0 } else { 1.0 };
        scales.extend(scale.to_le_bytes());
        #[expect(
            clippy::cast_possible_truncation,
            reason = "rounded and clamped to i8 range"
        )]
        values.extend(
            floats
                .iter()
                .map(|v| ((v / scale).round().clamp(-127.0, 127.0) as i8).cast_unsigned()),
        );
    }
    let mut table = b"SVE1".to_vec();
    table.extend(u32::try_from(rows)?.to_le_bytes());
    table.extend(u32::try_from(dim)?.to_le_bytes());
    table.extend(scales);
    table.extend(values);
    Ok(table)
}

fn write_atomically(path: &Path, bytes: &[u8]) -> anyhow::Result<()> {
    let partial = path.with_extension("partial");
    fs::write(&partial, bytes).with_context(|| format!("write {}", partial.display()))?;
    fs::rename(&partial, path).with_context(|| format!("move into {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A release built without the model would lose search by meaning without
    /// anyone being told, so the workflow fetches it and the build requires it.
    #[test]
    fn the_release_workflow_fetches_the_model_and_requires_it() {
        let root = crate::root().expect("test runs from the invoked workspace");
        let workflow = fs::read_to_string(root.join(".github/workflows/release.yml"))
            .expect("shipped release workflow");
        let fetch = workflow
            .find("run: cargo xtask fetch-embedder")
            .expect("the release fetches the model");
        let build = workflow
            .find("cargo build --release --locked --package sovra-app")
            .expect("the release builds the app");
        assert!(fetch < build, "the model is fetched before the build");
        assert!(workflow.contains("SOVRA_REQUIRE_EMBEDDER: \"1\""));
    }

    #[test]
    fn vocab_is_written_in_id_order() {
        let json = br###"{"model":{"type":"WordPiece","vocab":{"b":1,"a":0,"##c":2}}}"###;
        assert_eq!(vocab_lines(json).unwrap(), "a\nb\n##c\n");
        let sparse = br#"{"model":{"type":"WordPiece","vocab":{"a":0,"b":5}}}"#;
        assert!(vocab_lines(sparse).is_err());
    }

    #[test]
    fn quantise_keeps_row_direction() {
        let header = br#"{"embeddings":{"dtype":"F32","shape":[1,512],"data_offsets":[0,2048]}}"#;
        let mut file = (header.len() as u64).to_le_bytes().to_vec();
        file.extend(header);
        let row: Vec<f32> = (0..512_u16).map(|i| f32::from(i) - 256.0).collect();
        file.extend(row.iter().flat_map(|v| v.to_le_bytes()));
        let table = quantise(&file).unwrap();
        assert_eq!(&table[..4], b"SVE1");
        assert_eq!(table.len(), 12 + 4 + 512);
        let scale = f32::from_le_bytes(table[12..16].try_into().unwrap());
        assert!((scale - 256.0 / 127.0).abs() < 1e-5);
        assert_eq!(table[16].cast_signed(), -127);
    }
}
