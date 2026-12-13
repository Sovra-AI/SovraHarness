//! Compiles the resident speech helper when a C compiler is available.
//! A missing compiler leaves read-aloud on the one-shot executable.

use std::{env, path::PathBuf, process::Command};

fn emit(line: &str) {
    use std::io::Write as _;
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(line.as_bytes());
    let _ = out.write_all(b"\n");
}

fn compiler() -> Option<&'static str> {
    for name in ["clang", "cc", "gcc"] {
        if Command::new(name)
            .arg("--version")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
        {
            return Some(name);
        }
    }
    None
}

fn main() {
    emit("cargo:rerun-if-changed=build.rs");
    emit("cargo:rerun-if-changed=tts_session.c");
    emit("cargo:rustc-check-cfg=cfg(tts_session)");
    let Some(compiler) = compiler() else {
        return;
    };
    let Some(out_dir) = env::var_os("OUT_DIR").map(PathBuf::from) else {
        return;
    };
    let dest = out_dir.join(if cfg!(windows) {
        "sovra-tts-session.exe"
    } else {
        "sovra-tts-session"
    });
    let mut command = Command::new(compiler);
    command
        .arg("-O2")
        .arg("-std=c11")
        .arg("-o")
        .arg(&dest)
        .arg("tts_session.c");
    if cfg!(target_os = "linux") {
        command.arg("-ldl");
    }
    if command.status().is_ok_and(|status| status.success()) && dest.is_file() {
        emit("cargo:rustc-cfg=tts_session");
        emit(&format!(
            "cargo:rustc-env=SOVRA_TTS_SESSION={}",
            dest.display()
        ));
    }
}
