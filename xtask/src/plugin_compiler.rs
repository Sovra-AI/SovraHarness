//! Makes plugin crate identifiers independent of Cargo's build-host metadata.

use std::ffi::{OsStr, OsString};
use std::process::{Command, ExitCode};

use anyhow::{Context as _, bail};

/// Set only on the nested Cargo invocation for the repository's code plugin.
pub(crate) const METADATA_ENV: &str = "SOVRA_PLUGIN_RUSTC_METADATA";

/// Cargo invokes this executable as its compiler wrapper while building the plugin.
pub(crate) fn run(seed: &OsStr) -> anyhow::Result<ExitCode> {
    let mut arguments = std::env::args_os().skip(1);
    let compiler = arguments
        .next()
        .context("plugin compiler wrapper needs rustc")?;
    let args: Vec<_> = arguments.collect();
    let args = match (
        std::env::var_os("CARGO_PKG_NAME"),
        std::env::var_os("CARGO_PKG_VERSION"),
    ) {
        (Some(name), Some(version)) => {
            let mut metadata = seed.to_os_string();
            metadata.push("-");
            metadata.push(name);
            metadata.push("-");
            metadata.push(version);
            compiler_args(&args, metadata)
        }
        // Cargo queries the compiler before selecting a package.
        (None, None) => args,
        _ => bail!("plugin compiler wrapper needs both package name and version"),
    };
    let status = Command::new(compiler)
        .args(args)
        .status()
        .context("run the plugin compiler")?;
    Ok(if status.success() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

fn compiler_args(args: &[OsString], metadata: impl AsRef<OsStr>) -> Vec<OsString> {
    let wasm = args
        .windows(2)
        .any(|pair| pair[0] == "--target" && pair[1] == "wasm32-unknown-unknown")
        || args
            .iter()
            .any(|arg| arg == "--target=wasm32-unknown-unknown");
    if !wasm {
        return args.to_vec();
    }
    let mut normalized = Vec::with_capacity(args.len());
    let mut arguments = args.iter().peekable();
    let mut replaced = false;
    while let Some(arg) = arguments.next() {
        if (arg == "-C" || arg == "--codegen")
            && arguments.peek().is_some_and(|next| {
                next.to_str()
                    .is_some_and(|value| value.starts_with("metadata="))
            })
        {
            arguments.next();
            replaced = true;
        } else if arg.to_str().is_some_and(|value| {
            value.starts_with("-Cmetadata=") || value.starts_with("--codegen=metadata=")
        }) {
            replaced = true;
        } else {
            normalized.push(arg.clone());
        }
    }
    if replaced {
        let mut flag = OsString::from("-Cmetadata=");
        flag.push(metadata);
        normalized.push(flag);
    }
    normalized
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(words: &[&str]) -> Vec<OsString> {
        words.iter().map(OsString::from).collect()
    }

    #[test]
    fn macos_and_linux_metadata_produce_the_same_wasm_compiler_inputs() {
        let macos = args(&[
            "--crate-name",
            "serde_core",
            "--target",
            "wasm32-unknown-unknown",
            "-C",
            "metadata=macos-build-script-hash",
            "-C",
            "opt-level=z",
        ]);
        let linux = args(&[
            "--crate-name",
            "serde_core",
            "--target",
            "wasm32-unknown-unknown",
            "-Cmetadata=linux-build-script-hash",
            "-C",
            "opt-level=z",
        ]);
        assert_eq!(
            compiler_args(&macos, "locked-serde_core-1.0.230"),
            compiler_args(&linux, "locked-serde_core-1.0.230")
        );
    }

    #[test]
    fn host_build_scripts_and_compiler_probes_keep_their_arguments() {
        for original in [
            args(&["--crate-name", "build_script_build", "-C", "metadata=host"]),
            args(&["-vV"]),
            args(&["--print=cfg", "--target", "wasm32-unknown-unknown"]),
        ] {
            assert_eq!(compiler_args(&original, "locked-package-1.0.0"), original);
        }
    }

    #[test]
    fn normalization_preserves_paths_codegen_and_distinct_package_versions() {
        let original = args(&[
            "--target=wasm32-unknown-unknown",
            "--codegen=metadata=host",
            "-C",
            "extra-filename=-cargo-cache-key",
            "-C",
            "opt-level=z",
            "--extern",
            "dependency=/a path/libdependency.rlib",
        ]);
        let expected = args(&[
            "--target=wasm32-unknown-unknown",
            "-C",
            "extra-filename=-cargo-cache-key",
            "-C",
            "opt-level=z",
            "--extern",
            "dependency=/a path/libdependency.rlib",
            "-Cmetadata=locked-serde_core-1.0.230",
        ]);
        assert_eq!(
            compiler_args(&original, "locked-serde_core-1.0.230"),
            expected
        );
        assert_ne!(
            compiler_args(&original, "locked-serde_core-1.0.230"),
            compiler_args(&original, "locked-serde_core-1.0.231")
        );
    }
}
