//! Launch through `LaunchServices` so macOS attributes privacy prompts to Sovra.
use anyhow::{Context as _, bail};
use std::{
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

pub(crate) fn run(root: &Path, target: &Path, state: &Path, second: bool) -> anyhow::Result<()> {
    crate::run(
        Command::new(env!("CARGO"))
            .args(["build", "--package", "sovra-app"])
            .current_dir(root),
    )?;
    let (name, identifier) = if second {
        (
            "Sovra Development 2",
            "com.sovra.harness.development.second",
        )
    } else {
        ("Sovra Development", "com.sovra.harness.development")
    };
    let bundle = state.join(format!("{name}.app"));
    let contents = bundle.join("Contents");
    let binary = contents.join("MacOS/sovra");
    let pattern = process_pattern(&binary);
    if Command::new("/usr/bin/pgrep")
        .args(["-f", &pattern])
        .stdout(Stdio::null())
        .status()?
        .success()
    {
        bail!(
            "Sovra Development is still open. Quit that window before launching another development session."
        );
    }
    std::fs::create_dir_all(contents.join("MacOS"))?;
    std::fs::create_dir_all(contents.join("Resources"))?;
    std::fs::copy(target.join("debug/sovra"), &binary)
        .context("copy development executable into its app bundle")?;
    crate::auth_plugin::stage(root, &contents.join("MacOS"))?;
    let template = std::fs::read_to_string(root.join("packaging/macos/Info.plist.in"))?;
    std::fs::write(
        contents.join("Info.plist"),
        development_plist(&template, name, identifier),
    )?;
    // A separate, stable development identity never changes release permissions.
    crate::run(
        Command::new("/usr/bin/codesign")
            .args(["--force", "--sign", "-", "--identifier", identifier])
            .arg(&bundle),
    )?;

    let log = state.join("app.log");
    std::fs::write(&log, [])?;
    println!(
        "Launching Sovra Development. Application log: {}",
        log.display()
    );
    let _tail = OwnedChild(
        Command::new("/usr/bin/tail")
            .args(["-n", "+1", "-f"])
            .arg(&log)
            .spawn()?,
    );
    let (interrupted, signals) = mpsc::channel();
    ctrlc::set_handler(move || {
        let _ = interrupted.send(());
    })
    .context("install development launch shutdown handler")?;
    let mut launch = Command::new("/usr/bin/open");
    launch
        .args(["-n", "-W", "--stdout"])
        .arg(&log)
        .arg("--stderr")
        .arg(&log)
        .arg(&bundle)
        .env("SOVRA_DEV", "1");
    launch.env("SOVRA_SECOND_DEVELOPMENT", if second { "1" } else { "0" });
    if std::env::var_os("RUST_BACKTRACE").is_none() {
        launch.env("RUST_BACKTRACE", "1");
    }
    let mut child = OwnedChild(
        launch
            .spawn()
            .context("launch development app through LaunchServices")?,
    );
    let mut stopping = None;
    loop {
        if signals.recv_timeout(Duration::from_millis(100)).is_ok() {
            stopping.get_or_insert_with(Instant::now);
        }
        if let Some(started) = stopping {
            // The app is launched by macOS, outside the terminal process group.
            // Retry during startup so Ctrl-C cannot leave a late-starting GUI behind.
            let _ = Command::new("/usr/bin/pkill")
                .args(["-TERM", "-f", &pattern])
                .status();
            if started.elapsed() >= Duration::from_secs(5) {
                bail!("development launch interrupted");
            }
        }
        if let Some(status) = child.0.try_wait()? {
            if !status.success() && stopping.is_none() {
                bail!("LaunchServices exited with {status}");
            }
            return Ok(());
        }
    }
}

fn development_plist(template: &str, name: &str, identifier: &str) -> String {
    template
        .replace("@VERSION@", env!("CARGO_PKG_VERSION"))
        .replace(
            "@SHORT_VERSION@",
            env!("CARGO_PKG_VERSION")
                .split(['-', '+'])
                .next()
                .expect("Cargo version has a numeric part"),
        )
        .replace("@ICON@", "DefaultApp.icns")
        .replace(
            "<string>Sovra</string>",
            &format!("<string>{name}</string>"),
        )
        .replace(
            "<string>com.sovra.harness</string>",
            &format!("<string>{identifier}</string>"),
        )
}

fn process_pattern(binary: &Path) -> String {
    let mut pattern = String::from("^");
    for ch in binary.to_string_lossy().chars() {
        if ".\\^$*+?()[]{}|".contains(ch) {
            pattern.push('\\');
        }
        pattern.push(ch);
    }
    pattern.push('$');
    pattern
}

struct OwnedChild(Child);
impl Drop for OwnedChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn development_bundle_retains_microphone_purpose_and_has_its_own_identity() {
        let plist = development_plist(
            include_str!("../../packaging/macos/Info.plist.in"),
            "Sovra Development",
            "com.sovra.harness.development",
        );
        assert!(plist.contains("NSMicrophoneUsageDescription"));
        assert!(plist.contains("<string>com.sovra.harness.development</string>"));
        assert!(plist.contains("<string>Sovra Development</string>"));
        assert!(!plist.contains("@VERSION@"));
        assert!(!plist.contains("<string>com.sovra.harness</string>"));
    }
    #[test]
    fn shutdown_matches_only_the_owned_executable() {
        assert_eq!(
            process_pattern(Path::new("/a.b/Sovra Development.app/Contents/MacOS/sovra")),
            "^/a\\.b/Sovra Development\\.app/Contents/MacOS/sovra$"
        );
    }
}
