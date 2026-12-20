//! The development Sovra that may still be running, with or without a window.
//!
//! Closing Sovra's window leaves it running while agents work, so the slot of
//! `cargo xtask dev` can be taken by a copy nobody sees. The copy itself answers
//! `sovra --status --json`, `--show` and `--stop-agents` (`docs/development.md`).

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context as _, bail};

/// Beside the staged program: which file there understands the three words. An older
/// program would open a second window for an argument it does not know.
const ANSWERS: &str = "answers-status";

/// The program this slot started last.
pub(crate) struct Slot<'a> {
    pub(crate) state: &'a Path,
    pub(crate) program: PathBuf,
    pub(crate) second: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Copy {
    /// None, or one from before copies could answer.
    Unknown,
    /// This slot's earlier build.
    Earlier { line: String },
    /// It is saving and about to end by itself.
    Closing,
    /// Another build (an installed Sovra, another worktree) has the same data folder.
    Other { program: PathBuf },
    /// Something holds the data folder and does not answer.
    Silent,
}

impl Slot<'_> {
    /// Remembers that the program now staged in this slot answers.
    pub(crate) fn staged(&self) -> anyhow::Result<()> {
        std::fs::write(self.state.join(ANSWERS), fingerprint(&self.program)?)
            .context("note the staged development program")
    }

    fn answers(&self) -> bool {
        std::fs::read_to_string(self.state.join(ANSWERS)).is_ok_and(|noted| {
            fingerprint(&self.program).is_ok_and(|fingerprint| noted == fingerprint)
        })
    }

    fn command(&self, arguments: &[&str]) -> Command {
        let mut command = Command::new(&self.program);
        command.args(arguments).env("SOVRA_DEV", "1").env(
            "SOVRA_SECOND_DEVELOPMENT",
            if self.second { "1" } else { "0" },
        );
        command
    }

    pub(crate) fn copy(&self) -> anyhow::Result<Copy> {
        if !self.answers() {
            return Ok(Copy::Unknown);
        }
        let output = self
            .command(&["--status", "--json"])
            .output()
            .context("ask the running Sovra what it is doing")?;
        match output.status.code() {
            Some(0) => {}
            Some(3) => return Ok(Copy::Silent),
            _ => return Ok(Copy::Unknown),
        }
        read_status(&output.stdout, &self.program)
    }

    /// Brings its window forward. Starts nothing.
    pub(crate) fn show(&self) -> anyhow::Result<()> {
        let status = self.command(&["--show"]).status().context("show Sovra")?;
        if !status.success() {
            bail!("The running Sovra could not show its window.");
        }
        Ok(())
    }

    /// Asks it to save and end, and waits until it has.
    pub(crate) fn stop(&self) -> anyhow::Result<()> {
        let status = self
            .command(&["--stop-agents", "--yes"])
            .status()
            .context("stop the running Sovra")?;
        // 1: it ended by itself before it was asked.
        if !matches!(status.code(), Some(0 | 1)) {
            bail!("The running Sovra did not stop. Its work was left alone.");
        }
        Ok(())
    }
}

fn read_status(json: &[u8], program: &Path) -> anyhow::Result<Copy> {
    let status: serde_json::Value =
        serde_json::from_slice(json).context("read the running Sovra's answer")?;
    if status["stopping"] == true {
        return Ok(Copy::Closing);
    }
    let running = PathBuf::from(status["executable"].as_str().unwrap_or_default());
    // A replaced program file reads as "… (deleted)" on Linux.
    let name = running.to_string_lossy();
    let running = PathBuf::from(name.strip_suffix(" (deleted)").unwrap_or(&name));
    let same = running == program
        || matches!(
            (running.canonicalize(), program.canonicalize()),
            (Ok(running), Ok(program)) if running == program
        );
    if !same {
        return Ok(Copy::Other { program: running });
    }
    Ok(Copy::Earlier {
        line: if status["window"] == "closed" {
            "Sovra is already running with its window closed."
        } else {
            "Sovra is already running."
        }
        .to_owned(),
    })
}

fn fingerprint(program: &Path) -> anyhow::Result<String> {
    let metadata = std::fs::metadata(program)?;
    let changed = metadata
        .modified()?
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    Ok(format!("{} {}", metadata.len(), changed.as_nanos()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_answer_tells_an_earlier_build_from_another_sovra() {
        let program = Path::new("/w/target/dev/sovra");
        let read = |json: &str| read_status(json.as_bytes(), program).unwrap();
        assert_eq!(
            read(r#"{"executable":"/w/target/dev/sovra (deleted)","window":"closed"}"#),
            Copy::Earlier {
                line: "Sovra is already running with its window closed.".into()
            }
        );
        assert_eq!(
            read(r#"{"executable":"/w/target/dev/sovra","window":"open"}"#),
            Copy::Earlier {
                line: "Sovra is already running.".into()
            }
        );
        assert_eq!(
            read(r#"{"executable":"/opt/sovra/sovra","window":"open"}"#),
            Copy::Other {
                program: "/opt/sovra/sovra".into()
            }
        );
        assert_eq!(
            read(r#"{"executable":"/w/target/dev/sovra","stopping":true}"#),
            Copy::Closing
        );
        assert!(read_status(b"hello", program).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_program_is_asked_only_when_it_is_the_one_that_was_noted() {
        use std::os::unix::fs::PermissionsExt as _;
        let state = std::env::temp_dir().join(format!("sovra-slot-{}", std::process::id()));
        std::fs::create_dir_all(&state).unwrap();
        let program = state.join("sovra");
        let write = |body: &str| {
            std::fs::write(&program, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        let slot = Slot {
            state: &state,
            program: program.clone(),
            second: false,
        };
        // A build from before copies could answer: it must never be run to ask.
        write("touch \"$0.ran\"");
        assert_eq!(slot.copy().unwrap(), Copy::Unknown);
        assert!(!state.join("sovra.ran").exists());

        write(
            "case \"$1\" in --status) echo \"{\\\"executable\\\":\\\"$0\\\",\\\"window\\\":\\\"closed\\\"}\";; --show) touch \"$0.shown\";; --stop-agents) test \"$2\" = --yes && exit 3;; *) touch \"$0.ran\";; esac",
        );
        slot.staged().unwrap();
        assert!(matches!(slot.copy().unwrap(), Copy::Earlier { .. }));
        slot.show().unwrap();
        assert!(state.join("sovra.shown").exists());
        assert!(slot.stop().is_err(), "a copy that stays is said to stay");

        // Replaced by something else since: not asked any more.
        write("touch \"$0.ran\" # another length");
        assert_eq!(slot.copy().unwrap(), Copy::Unknown);
        assert!(!state.join("sovra.ran").exists());
        std::fs::remove_dir_all(state).unwrap();
    }
}
