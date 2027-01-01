//! Crate layering rules, checked against `cargo metadata`.
//!
//! This table *is* the architecture. Dependencies point inward toward `sovra-core`;
//! adding a crate or an edge means editing this table in the same change, with a reason.

use std::path::Path;
use std::process::Command;

use anyhow::{Context as _, bail};
use serde_json::Value;

/// Allowed internal dependencies (normal, build and dev) for each workspace crate.
const LAYERS: &[(&str, &[&str])] = &[
    ("sovra-core", &[]),
    // Native microphone/speaker APIs and WAV codecs are an independent IO boundary.
    ("sovra-audio", &["sovra-core"]),
    ("sovra-adk", &["sovra-core"]),
    // Document codecs and managed attachment IO are a separate adapter dependency
    // set. Runtime receives the core FileStore port from the composition root.
    ("sovra-files", &["sovra-core"]),
    // Skill package IO and bounded YAML parsing stay behind the core SkillStore port.
    ("sovra-skills", &["sovra-core"]),
    // Google sign-in, keychain-held tokens and Google REST are their own IO boundary
    // behind the core GoogleConnector port; runtime receives it from the composition root.
    ("sovra-google", &["sovra-core", "sovra-oauth"]),
    // Shared native OAuth socket/PKCE boundary prevents Google and Microsoft
    // from maintaining separate callback parsers and cancellation mechanisms.
    ("sovra-oauth", &["sovra-core"]),
    // Microsoft Graph and rotating Microsoft credentials form a separate IO port;
    // only the native callback/PKCE implementation is shared with Google.
    ("sovra-microsoft", &["sovra-core", "sovra-oauth"]),
    // GitHub sign-in (device flow or a pasted key), keychain-held access and GitHub REST
    // are their own IO boundary behind the core GitHubConnector port, like Google.
    ("sovra-github", &["sovra-core"]),
    // Provider HTTP, catalog persistence and OS credentials form an IO boundary;
    // core stays pure, and UI receives only protocol data through runtime.
    ("sovra-providers", &["sovra-core"]),
    (
        "sovra-runtime",
        &[
            "sovra-core",
            "sovra-adk",
            "sovra-providers",
            // Dev-dependency only. The plugin mining test loads WasmCodeEngine,
            // the sealed box production uses. The runtime library still receives
            // that engine from sovra-app and does not name wasmi.
            "sovra-wasm",
        ],
    ),
    ("sovra-store-surreal", &["sovra-core"]),
    // The WhatsApp Web client (its own crypto, protobuf and credential-store dependency
    // set) implements the core `MessagingChannel` port; runtime only sees the port.
    ("sovra-whatsapp", &["sovra-core"]),
    // Telegram's official Bot API over HTTPS; same core port, its own HTTP dependency set.
    ("sovra-telegram", &["sovra-core"]),
    // Peer-to-peer groups: iroh (QUIC, hole punching, relays, Ed25519 device keys) is its
    // own dependency set behind the core GroupTransport/GroupStore ports. It names no
    // tokio: the runtime drives its futures and hands in the spawner (roadmap D2).
    ("sovra-mesh", &["sovra-core"]),
    // Local training: the Burn deep-learning framework (CPU by default, CubeCL GPU
    // backends behind a feature) is a heavy, distinct dependency set. It implements
    // the core `TrainingEngine` and swarm `Objective` ports, so only plain data
    // (parameter values, model files, hardware facts) ever leaves it.
    ("sovra-train", &["sovra-core"]),
    // Plugin code runs in a WebAssembly interpreter, its own dependency set behind
    // the core PluginCodeEngine port; runtime receives the engine from the composition root.
    ("sovra-wasm", &["sovra-core"]),
    // Laya, the local decision model that sorts messages by difficulty: candle tensors,
    // a tokenizer and 640 MB of weights are a distinct dependency set behind the core
    // DifficultyJudge/LayaLoader ports; runtime receives the loader from the root.
    ("sovra-laya", &["sovra-core"]),
    // Teaching real AI models: candle tensors, a tokenizer and a safetensors reader
    // (the same crates Laya compiles in) are a distinct dependency set behind the core
    // TuneEngine port. Kept apart from sovra-train so Burn and candle never meet in one
    // crate; runtime receives the engine from the composition root.
    ("sovra-tune", &["sovra-core"]),
    // The search helper built into Sovra: a 32 MB model compiled into the binary, with
    // the build script that decides whether it is there. Its own crate so only the
    // composition root links the model and no other crate's tests carry it; it reaches
    // the runtime through core's TextEmbedder port as a BuiltInSearchHelper.
    ("sovra-embed", &["sovra-core"]),
    (
        "sovra-ui",
        &[
            "sovra-core",
            "sovra-runtime",
            // Dev-dependency only. The Knowledge Files headless test scans a real
            // folder with LocalFileIndex and renders that catalogue. The UI library
            // still receives files only as runtime events.
            "sovra-files",
        ],
    ),
    (
        "sovra-app",
        &[
            "sovra-audio",
            "sovra-core",
            "sovra-files",
            "sovra-github",
            "sovra-google",
            // Composition root supplies Microsoft Graph through its core port.
            "sovra-microsoft",
            "sovra-mesh",
            "sovra-providers",
            "sovra-runtime",
            "sovra-skills",
            "sovra-store-surreal",
            "sovra-telegram",
            // Composition root supplies the Burn learner through the core training port.
            "sovra-train",
            "sovra-ui",
            "sovra-whatsapp",
            // Composition root supplies the plugin code sandbox through its core port.
            "sovra-wasm",
            // Composition root supplies the Laya loader through its core port.
            "sovra-laya",
            // Composition root supplies the real-model teaching engine through its core port.
            "sovra-tune",
            // Composition root supplies the built-in search helper through its core port.
            "sovra-embed",
        ],
    ),
    ("xtask", &[]),
];

/// External crates that exactly one workspace crate may depend on directly.
const EXTERNAL_OWNERS: &[(&str, &str, &str)] = &[
    (
        "tokio",
        "sovra-runtime",
        "async lives in sovra-runtime; the UI talks to it over channels",
    ),
    (
        "rmcp",
        "sovra-runtime",
        "incoming MCP sessions own async IO and cancellation in the runtime",
    ),
    ("gpui-kit", "sovra-ui", "GPUI is confined to sovra-ui"),
    // Browser views are a rendering concern; installed bytes and checked bridge
    // messages still cross core's protocol, with persistence and tool IO in runtime.
    (
        "wry",
        "sovra-ui",
        "native plugin workspace views are confined to sovra-ui",
    ),
    (
        "gtk",
        "sovra-ui",
        "only the Linux webview event source needs GTK integration",
    ),
    (
        "gdkx11",
        "sovra-ui",
        "only the Linux webview is placed inside Sovra's X11 window",
    ),
    (
        "whatsapp-rust",
        "sovra-whatsapp",
        "the WhatsApp Web client is confined to the sovra-whatsapp adapter crate",
    ),
    (
        "qrcode",
        "sovra-whatsapp",
        "QR grids are produced by the WhatsApp adapter; the UI only paints the matrix",
    ),
    (
        "iroh",
        "sovra-mesh",
        "peer-to-peer networking and the device key are confined to the mesh adapter",
    ),
    (
        "surrealdb",
        "sovra-store-surreal",
        "the database is an implementation detail behind the MemoryStore port",
    ),
    (
        "burn",
        "sovra-train",
        "tensors and autodiff stay behind the core training ports; no other crate names Burn",
    ),
    (
        "sysinfo",
        "sovra-train",
        "hardware probing is the training adapter's job; core carries the facts as plain data",
    ),
    (
        "wasmi",
        "sovra-wasm",
        "plugin code runs only inside the sandbox adapter, behind the core PluginCodeEngine port",
    ),
    (
        "laya-candle",
        "sovra-laya",
        "the decision model and its candle tensors stay behind the core DifficultyJudge port",
    ),
    (
        "candle-core",
        "sovra-tune",
        "real models' tensors stay behind the core TuneEngine port; Laya reaches candle only through laya-candle",
    ),
    (
        "candle-nn",
        "sovra-tune",
        "real models' tensors stay behind the core TuneEngine port",
    ),
    (
        "tokenizers",
        "sovra-tune",
        "turning text into a real model's pieces is the tune engine's job",
    ),
    (
        "safetensors",
        "sovra-tune",
        "downloaded weights are read only by the tune engine",
    ),
    (
        "velopack",
        "sovra-app",
        "installer/updater hooks belong to the composition root",
    ),
    (
        "tikv-jemallocator",
        "sovra-app",
        "which allocator the program uses is decided once, where it is put together",
    ),
    (
        "adk-core",
        "sovra-adk",
        "ADK-Rust is confined to the sovra-adk adapter crate",
    ),
    (
        "adk-agent",
        "sovra-adk",
        "ADK-Rust is confined to the sovra-adk adapter crate",
    ),
    (
        "adk-model",
        "sovra-adk",
        "ADK-Rust is confined to the sovra-adk adapter crate",
    ),
    (
        "adk-runner",
        "sovra-adk",
        "ADK-Rust is confined to the sovra-adk adapter crate",
    ),
    (
        "adk-session",
        "sovra-adk",
        "ADK-Rust is confined to the sovra-adk adapter crate",
    ),
    (
        "adk-tool",
        "sovra-adk",
        "ADK-Rust is confined to the sovra-adk adapter crate",
    ),
    (
        "adk-ui",
        "sovra-adk",
        "ADK-Rust is confined to the sovra-adk adapter crate",
    ),
];

/// External crates no workspace crate may depend on directly, tests included.
/// AGENTS.md: GPUI is imported through `gpui_kit` only. Until this list existed
/// (code review finding 15.19) any crate, `sovra-ui` included, could add these
/// and `check-deps` still passed, because only `gpui-kit` itself was named above.
const FORBIDDEN_EXTERNAL: &[(&str, &str)] = &[
    ("gpui", "import GPUI through gpui-kit (`gpui_kit::*`)"),
    ("gpui-pre", "import GPUI through gpui-kit (`gpui_kit::*`)"),
    (
        "gpui-component",
        "import components through gpui-kit (`gpui_kit::component`)",
    ),
];

fn forbidden_everywhere(dependency: &str) -> Option<&'static str> {
    FORBIDDEN_EXTERNAL
        .iter()
        .find(|(name, _)| *name == dependency)
        .map(|(_, reason)| *reason)
}

/// Whether a manifest has `[lints]` followed by `workspace = true`. Line endings
/// are normalised first: a checkout with CRLF endings holds the same rule.
fn inherits_workspace_lints(manifest: &str) -> bool {
    manifest
        .replace("\r\n", "\n")
        .contains("[lints]\nworkspace = true")
}

/// External crates `sovra-core` may use: pure, no IO, no async runtime, no GUI.
/// `serde_json` parses search source JSON (Mwmbl, Wikipedia, `SearXNG`) for ranking. It performs no IO.
/// `url` and `sha2` are pure: web-address checks and the PKCE S256 challenge. They open nothing.
/// `blake3` is pure hashing like `sha2`: content addresses and Merkle nodes for the swarm audit
/// ledger (roadmap D5 chose BLAKE3 for shared records). It opens nothing and spawns nothing.
const CORE_ALLOWED_EXTERNAL: &[&str] = &[
    // Connected evidence uses the same pure CSV, calendar and Snowball rules in
    // all three source adapters. None of these parsers reads files or clocks.
    "csv",
    "rust-stemmers",
    "rust_decimal",
    "time",
    // Time-zone arithmetic for schedules: a wall-clock time ("weekdays at 9")
    // becomes an instant through the zone's own rules (daylight saving gaps and
    // folds, half-hour zones). Core only uses `TimeZone` values the runtime hands
    // in; `core_reads_no_zone_or_clock` below keeps it from finding the system
    // zone, opening the zone database or reading the clock.
    "jiff",
    "blake3",
    "serde",
    "serde_json",
    "sha2",
    "thiserror",
    "async-trait",
    "url",
];

/// `jiff` calls that read this computer (its zone, the zone database, the clock).
/// Core receives zones and instants from the runtime instead, so it stays pure.
const CORE_FORBIDDEN_JIFF: &[&str] = &[
    "TimeZone::system",
    "TimeZone::try_system",
    "TimeZone::get",
    "TimeZone::try_get",
    "tz::db",
    "Timestamp::now",
    "Zoned::now",
    "Date::today",
];

/// Every `.rs` file under `crate_dir` (sources, tests and benches) that uses a
/// [`CORE_FORBIDDEN_JIFF`] call. Tests build zones from POSIX rules instead.
fn core_reads_no_zone_or_clock(crate_dir: &Path) -> anyhow::Result<Vec<String>> {
    let mut violations = Vec::new();
    let mut pending = vec![crate_dir.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in
            std::fs::read_dir(&dir).with_context(|| format!("reading {}", dir.display()))?
        {
            let path = entry?.path();
            if path.is_dir() {
                pending.push(path);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                let text = std::fs::read_to_string(&path)?;
                for call in CORE_FORBIDDEN_JIFF {
                    if text.contains(call) {
                        violations.push(format!(
                            "`sovra-core` must not read the computer's zone, zone database or \
                             clock: `{call}` in {} (the runtime passes a TimeZone in)",
                            path.display()
                        ));
                    }
                }
            }
        }
    }
    Ok(violations)
}

pub(crate) fn check(root: &Path) -> anyhow::Result<()> {
    let output = Command::new(env!("CARGO"))
        .args(["metadata", "--format-version", "1", "--no-deps"])
        .current_dir(root)
        .output()
        .context("failed to run cargo metadata")?;
    if !output.status.success() {
        bail!(
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let metadata: Value = serde_json::from_slice(&output.stdout)?;
    let packages = metadata["packages"]
        .as_array()
        .context("no packages in metadata")?;
    let members: Vec<&str> = packages.iter().filter_map(|p| p["name"].as_str()).collect();

    let mut violations = Vec::new();
    for package in packages {
        let name = package["name"].as_str().unwrap_or_default();
        let Some((_, allowed)) = LAYERS.iter().find(|(crate_name, _)| *crate_name == name) else {
            violations.push(format!(
                "`{name}` is not in LAYERS (xtask/src/deps.rs): declare which crates it may depend on"
            ));
            continue;
        };
        for dep in package["dependencies"].as_array().into_iter().flatten() {
            let dep_name = dep["name"].as_str().unwrap_or_default();
            let is_dev = dep["kind"].as_str() == Some("dev");
            if members.contains(&dep_name) {
                if !allowed.contains(&dep_name) {
                    violations.push(format!(
                        "`{name}` must not depend on `{dep_name}` (allowed: {allowed:?})"
                    ));
                }
            } else if let Some(reason) = forbidden_everywhere(dep_name) {
                violations.push(format!(
                    "`{name}` must not depend on `{dep_name}` directly: {reason}"
                ));
            } else if let Some((_, owner, reason)) = EXTERNAL_OWNERS
                .iter()
                .find(|(krate, owner, _)| *krate == dep_name && *owner != name && !is_dev)
            {
                violations.push(format!(
                    "`{name}` must not depend on `{dep_name}`; only `{owner}` may ({reason})"
                ));
            } else if name == "sovra-core" && !is_dev && !CORE_ALLOWED_EXTERNAL.contains(&dep_name)
            {
                violations.push(format!(
                    "`sovra-core` must stay pure; `{dep_name}` is not in CORE_ALLOWED_EXTERNAL — \
                     put IO/async/GUI code in an adapter crate"
                ));
            }
        }
        if let Some(manifest) = package["manifest_path"].as_str() {
            let text = std::fs::read_to_string(manifest)?;
            if !inherits_workspace_lints(&text) {
                violations.push(format!(
                    "`{name}` must inherit workspace lints: add `[lints]\\nworkspace = true`"
                ));
            }
        }
    }

    violations.extend(core_reads_no_zone_or_clock(
        &root.join("crates/sovra-core"),
    )?);

    if violations.is_empty() {
        println!(
            "check-deps: {} crates respect the layering rules",
            packages.len()
        );
        Ok(())
    } else {
        bail!("layering violations:\n  - {}", violations.join("\n  - "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpui_itself_is_forbidden_everywhere_and_the_kit_is_not() {
        for name in ["gpui", "gpui-pre", "gpui-component"] {
            assert!(forbidden_everywhere(name).is_some(), "{name}");
        }
        // `gpui-kit` has an owner (sovra-ui) in EXTERNAL_OWNERS instead.
        assert!(forbidden_everywhere("gpui-kit").is_none());
        assert!(forbidden_everywhere("serde").is_none());
        assert!(
            EXTERNAL_OWNERS
                .iter()
                .any(|(name, owner, _)| *name == "gpui-kit" && *owner == "sovra-ui")
        );
    }

    #[test]
    fn lint_inheritance_is_found_with_either_line_ending() {
        assert!(inherits_workspace_lints(
            "[package]\nname = \"x\"\n\n[lints]\nworkspace = true\n"
        ));
        assert!(inherits_workspace_lints(
            "[package]\r\nname = \"x\"\r\n\r\n[lints]\r\nworkspace = true\r\n"
        ));
        assert!(!inherits_workspace_lints("[package]\nname = \"x\"\n"));
        assert!(!inherits_workspace_lints(
            "[lints]\nrust.unsafe_code = \"forbid\"\n"
        ));
    }
}
