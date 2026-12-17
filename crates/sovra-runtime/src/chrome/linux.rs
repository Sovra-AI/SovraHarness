//! Adds Google Chrome on Linux from Google's own package.
//!
//! The package manager needs the person's computer password. The desktop asks
//! for it in its own window; Sovra never sees it.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct Package {
    url: &'static str,
    file: &'static str,
    install: &'static [&'static str],
}

const DEB: Package = Package {
    url: "https://dl.google.com/linux/direct/google-chrome-stable_current_amd64.deb",
    file: "google-chrome.deb",
    install: &["/usr/bin/apt-get", "install", "-y"],
};

const RPM: Package = Package {
    url: "https://dl.google.com/linux/direct/google-chrome-stable_current_x86_64.rpm",
    file: "google-chrome.rpm",
    install: &["/usr/bin/dnf", "install", "-y"],
};

fn package(exists: impl Fn(&str) -> bool) -> Option<Package> {
    [DEB, RPM]
        .into_iter()
        .find(|package| exists(package.install[0]))
}

/// The program that asks for the password, in front of the package manager.
fn ask_for_password(
    askpass: bool,
    exists: impl Fn(&str) -> bool,
) -> Option<&'static [&'static str]> {
    if askpass && exists("/usr/bin/sudo") {
        Some(&["/usr/bin/sudo", "-A"])
    } else if exists("/usr/bin/pkexec") {
        Some(&["/usr/bin/pkexec"])
    } else {
        None
    }
}

pub(super) fn install(stage: &Path) -> std::io::Result<()> {
    let exists = |path: &str| Path::new(path).is_file();
    if !cfg!(target_arch = "x86_64") {
        return Err(unsupported("Google has no Chrome for this processor"));
    }
    let package = package(exists).ok_or_else(|| unsupported("no known package manager"))?;
    let askpass = std::env::var_os("SUDO_ASKPASS").is_some_and(|value| !value.is_empty());
    let ask = ask_for_password(askpass, exists)
        .ok_or_else(|| unsupported("nothing here can ask for the password"))?;
    std::fs::create_dir_all(stage)?;
    super::record_contact(stage, "dl.google.com")?;
    let file = Remove(stage.join(package.file));
    run(Command::new("curl")
        .args([
            "-fsSL",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "-o",
        ])
        .arg(&file.0)
        .arg(package.url))?;
    run(Command::new(ask[0])
        .args(&ask[1..])
        .args(package.install)
        .arg(&file.0))
}

/// The package is over 100 MB; it is not kept after the install.
struct Remove(PathBuf);

impl Drop for Remove {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn run(command: &mut Command) -> std::io::Result<()> {
    let program = command.get_program().to_owned();
    let output = command.stdin(Stdio::null()).output()?;
    if output.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&output.stderr);
    Err(std::io::Error::other(format!(
        "{} did not finish: {}",
        program.display(),
        said.trim()
    )))
}

fn unsupported(reason: &str) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::Unsupported, reason)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_package_and_the_password_window_fit_this_computer() {
        let debian = package(|path| path == "/usr/bin/apt-get").expect("apt");
        assert!(debian.url.starts_with("https://dl.google.com/"));
        assert!(debian.url.contains("_amd64.deb"));
        let fedora = package(|path| path == "/usr/bin/dnf").expect("dnf");
        assert!(fedora.url.contains("_x86_64.rpm"));
        assert!(package(|_| false).is_none());

        assert_eq!(ask_for_password(true, |_| true).expect("sudo")[1], "-A");
        assert_eq!(
            ask_for_password(false, |_| true),
            Some(&["/usr/bin/pkexec"][..])
        );
        assert_eq!(ask_for_password(true, |_| false), None);
    }
}
