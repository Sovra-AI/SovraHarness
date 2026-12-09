//! Builds this repository's own code plugin (`examples/code-plugin`) into the
//! `plugin.wasm` that sits beside `sovra-plugin.json` at the repository root, and
//! checks in CI that the committed file is exactly what its source builds to.
//!
//! The build is reproducible: dependencies are locked, and every absolute path
//! (toolchain, Cargo home, this checkout) is rewritten, so the published module
//! names no one's computer and the same source gives the same bytes on macOS
//! and Linux, with or without the `rust-src` component installed.
//!
//! Windows is the exception: the paths rustc embeds for dependencies keep their
//! backslashes after the rewrite (`/cargo\registry\…`), so a module built there
//! differs in those bytes. `plugin-wasm` refuses to write one, and `check-plugin`
//! there only proves the source still builds; CI compares the bytes on Linux.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context as _, bail};
use sha2::{Digest as _, Sha256};

const SOURCE: &str = "examples/code-plugin";
const TARGET: &str = "wasm32-unknown-unknown";
const ARTIFACT: &str = "sovra_date_helper.wasm";
const PUBLISHED: &str = "plugin.wasm";

/// `cargo xtask plugin-wasm`: rebuilds the module and writes it to the root.
pub(crate) fn write(root: &Path) -> anyhow::Result<()> {
    if cfg!(windows) {
        bail!(
            "{PUBLISHED} is built on macOS or Linux: a Windows build embeds backslash paths and would not match the published bytes."
        );
    }
    let built = build(root)?;
    std::fs::copy(&built, root.join(PUBLISHED)).context("write plugin.wasm")?;
    println!("wrote {PUBLISHED} from {SOURCE}");
    Ok(())
}

/// CI step: the committed module must match a fresh build of its source.
pub(crate) fn check(root: &Path) -> anyhow::Result<()> {
    let built = std::fs::read(build(root)?).context("read the fresh build")?;
    if cfg!(windows) {
        println!(
            "{SOURCE} builds. {PUBLISHED} is compared byte for byte on macOS and Linux only (see xtask/src/plugin.rs)."
        );
        return Ok(());
    }
    let published = std::fs::read(root.join(PUBLISHED)).context("read plugin.wasm")?;
    if built != published {
        bail!(
            "{PUBLISHED} does not match {SOURCE}. Run `cargo xtask plugin-wasm` and commit the result."
        );
    }
    println!("{PUBLISHED} matches {SOURCE}");
    Ok(())
}

fn build(root: &Path) -> anyhow::Result<PathBuf> {
    let source = root.join(SOURCE);
    // Cargo includes native build-script identifiers in target crate metadata
    // (rust-lang/cargo#8140). Normalize that metadata only for the plugin's wasm
    // compilations. The lock digest and package name/version distinguish crates;
    // putting the seed in Rust flags also invalidates Cargo's artifact cache.
    let lock = std::fs::read(source.join("Cargo.lock")).context("read plugin lockfile")?;
    let mut metadata = String::from("sovra-plugin-");
    for byte in Sha256::digest(lock) {
        write!(metadata, "{byte:02x}")?;
    }
    let compiler_wrapper = std::env::current_exe().context("find plugin compiler wrapper")?;
    let target_dir = root.join("target").join("code-plugin");
    let sysroot = output(
        Command::new("rustc")
            .args(["--print", "sysroot"])
            .current_dir(&source),
    )?;
    let cargo_home = std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cargo")))
        .context("find the Cargo home folder")?;
    let version = output(Command::new("rustc").arg("-vV").current_dir(&source))?;
    let commit = version
        .lines()
        .find_map(|line| line.strip_prefix("commit-hash: "))
        .context("read the compiler's commit from `rustc -vV`")?
        .trim();
    let std_source: PathBuf = [sysroot.trim(), "lib", "rustlib", "src", "rust"]
        .iter()
        .collect();
    // Unit separator, as Cargo expects in CARGO_ENCODED_RUSTFLAGS. When several
    // prefixes match a path, rustc applies the last one given.
    let flags = [
        format!("-Cmetadata={metadata}"),
        format!("--remap-path-prefix={}=/rust", sysroot.trim()),
        // With the `rust-src` component installed, rustc names standard library
        // files by their place in the toolchain; without it, by `/rustc/<commit>`.
        // Use the second name either way, or the bytes depend on that component.
        format!(
            "--remap-path-prefix={}=/rustc/{commit}",
            std_source.display()
        ),
        format!("--remap-path-prefix={}=/cargo", cargo_home.display()),
        format!("--remap-path-prefix={}=/plugin", source.display()),
    ]
    .join("\u{1f}");
    crate::run(
        Command::new(env!("CARGO"))
            .args([
                "build",
                "--release",
                "--locked",
                "--target",
                TARGET,
                "--target-dir",
            ])
            .arg(&target_dir)
            .env("CARGO_ENCODED_RUSTFLAGS", flags)
            .env(crate::plugin_compiler::METADATA_ENV, metadata)
            .env("RUSTC_WRAPPER", compiler_wrapper)
            .env_remove("RUSTC_WORKSPACE_WRAPPER")
            .env_remove("RUSTFLAGS")
            .current_dir(&source),
    )
    .with_context(|| {
        format!("build {SOURCE} (install the target with `rustup target add {TARGET}`)")
    })?;
    Ok(target_dir.join(TARGET).join("release").join(ARTIFACT))
}

fn output(command: &mut Command) -> anyhow::Result<String> {
    let out = command
        .output()
        .with_context(|| format!("failed to spawn {command:?}"))?;
    if !out.status.success() {
        bail!("{command:?} exited with {}", out.status);
    }
    String::from_utf8(out.stdout).context("tool output is not text")
}
