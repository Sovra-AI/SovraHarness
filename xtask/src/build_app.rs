//! Build the app once and use the executable Cargo actually produced.

use std::{
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use anyhow::{Context as _, bail, ensure};

pub(crate) fn native(root: &Path, args: &[String]) -> anyhow::Result<()> {
    let (platform, debug) = match args {
        [platform] => (platform.as_str(), false),
        [platform, flag] if flag == "--debug" => (platform.as_str(), true),
        _ => bail!("usage: cargo xtask build <mac|linux|windows|native> [--debug]"),
    };
    let (host, recipe) = match std::env::consts::OS {
        "macos" => ("mac", "build-mac"),
        "linux" => ("linux", "build-linux"),
        "windows" => ("windows", "build-windows"),
        other => bail!("Sovra desktop builds are unavailable on {other}"),
    };
    ensure!(
        matches!(platform, "mac" | "linux" | "windows" | "native"),
        "unknown build platform {platform:?}; choose mac, linux, windows or native"
    );
    ensure!(
        platform == host || platform == "native",
        "Run `just build-{platform}` on that platform. For this computer, run `just {recipe}`."
    );
    crate::embedder::fetch_or_warn(root);
    let binary = executable(root, !debug)?;
    println!("Built Sovra: {}", binary.display());
    Ok(())
}

pub(crate) fn executable(root: &Path, release: bool) -> anyhow::Result<PathBuf> {
    let profile = if release { "release" } else { "debug" };
    println!("Building Sovra ({profile}). Cargo will reuse existing build outputs.");
    let mut command = Command::new(env!("CARGO"));
    command
        .current_dir(root)
        .args([
            "build",
            "--locked",
            "--package",
            "sovra-app",
            "--bin",
            "sovra",
            "--message-format=json-render-diagnostics",
        ])
        .stdout(Stdio::piped());
    if release {
        command.arg("--release");
    }
    crate::without_package_metadata(&mut command);
    let mut cargo = command.spawn().context("start the Sovra Cargo build")?;
    let output = cargo.stdout.take().context("capture Cargo build output")?;
    let executable = read_executable(BufReader::new(output));
    let status = cargo.wait().context("wait for the Sovra Cargo build")?;
    ensure!(
        status.success(),
        "Sovra build failed ({status}). See Cargo's diagnostic above and rerun after fixing it."
    );
    executable?
        .filter(|path| path.is_file())
        .context("Cargo finished without a Sovra executable")
}

fn read_executable(output: impl BufRead) -> anyhow::Result<Option<PathBuf>> {
    let mut executable = None;
    for line in output.lines() {
        let line = line.context("read Cargo build output")?;
        let Ok(message) = serde_json::from_str::<serde_json::Value>(&line) else {
            println!("{line}");
            continue;
        };
        if message["reason"] == "compiler-artifact"
            && message["target"]["name"] == "sovra"
            && let Some(path) = message["executable"].as_str()
        {
            executable = Some(PathBuf::from(path));
        }
    }
    Ok(executable)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locates_the_actual_app_in_a_custom_target_directory() {
        let output = br#"{"reason":"compiler-artifact","target":{"name":"dependency"},"executable":"/unused"}
{"reason":"compiler-artifact","target":{"name":"sovra"},"executable":"/custom/target/debug/sovra"}
{"reason":"build-finished","success":true}
"#;
        assert_eq!(
            read_executable(&output[..]).unwrap(),
            Some(PathBuf::from("/custom/target/debug/sovra"))
        );
    }
}
