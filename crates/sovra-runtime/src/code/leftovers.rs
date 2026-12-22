//! Programs an earlier run of Sovra started for an agent and that are still going
//! after that run died.
//!
//! Every engine and command Sovra starts for an agent carries the mark
//! `SOVRA_RUN=<run id>:<session id>` (`sovra_core::code::unfinished::RUN_MARK`). On
//! Linux a program's starting environment can be read in `/proc`, so the programs of
//! a dead run are found by that mark, named, and stopped only when the person asks,
//! after the mark and the start time are checked again. Nothing without the mark is
//! ever touched, nor anything of this run, nor any running Sovra (whatever its path),
//! anything it started or anything that started it, nor a program that left the
//! session of the one shown. Other
//! systems cannot be searched this way: there Sovra says it cannot tell. Blocking.

use std::ffi::OsString;

use sovra_core::code::unfinished::{
    EarlierProgram, Interrupted, Leftovers, RUN_MARK, RunId, run_mark,
};

/// The mark for what this run starts for `session`, when the run has an id.
pub(super) fn mark(run: Option<&RunId>, session: &str) -> Option<(OsString, OsString)> {
    run.map(|run| {
        (
            OsString::from(RUN_MARK),
            OsString::from(run_mark(run, session)),
        )
    })
}

/// What is known of programs the interrupted runs started for `session`.
pub(super) fn look(interrupted: &Interrupted, session: &str, current: Option<&RunId>) -> Leftovers {
    let Interrupted::Known(record) = interrupted else {
        return Leftovers::without_looking(interrupted, linux::SEARCHABLE);
    };
    let marks: Vec<String> = record
        .runs()
        .filter(|run| Some(*run) != current)
        .map(|run| run_mark(run, session))
        .collect();
    linux::find(&marks).map_or_else(
        || Leftovers::without_looking(interrupted, false),
        |found| {
            if found.is_empty() {
                Leftovers::NoneFound
            } else {
                Leftovers::Found(found)
            }
        },
    )
}

/// Stops `programs`, as they were shown, with the programs they started that carry
/// the same mark. Each one is checked again just before it is signalled.
pub(super) async fn stop(
    interrupted: &Interrupted,
    session: &str,
    current: Option<&RunId>,
    programs: Vec<EarlierProgram>,
) -> Result<(), String> {
    let Interrupted::Known(record) = interrupted else {
        return Err("Sovra can't tell which programs that run started.".into());
    };
    let marks: Vec<String> = record
        .runs()
        .filter(|run| Some(*run) != current)
        .map(|run| run_mark(run, session))
        .collect();
    let signal = |how: Option<StopMode>| {
        let (marks, programs) = (marks.clone(), programs.clone());
        async move {
            tokio::task::spawn_blocking(move || linux::signal(&marks, &programs, how))
                .await
                .map_err(|_| "Stopping the programs stopped unexpectedly.".to_owned())?
        }
    };
    if signal(Some(StopMode::Request)).await? == 0 {
        return Ok(());
    }
    // A polite request first; what is still there after a moment is ended.
    for round in 0..40 {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        let how = (round == 25).then_some(StopMode::Force);
        if signal(how).await? == 0 {
            return Ok(());
        }
    }
    Err("A program from the earlier run would not stop. Try again in a moment.".into())
}

/// Whether a program is ended outright rather than asked to stop.
#[derive(Debug, Clone, Copy)]
enum StopMode {
    Request,
    Force,
}

#[cfg(target_os = "linux")]
mod linux {
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::{Path, PathBuf};

    use sovra_core::code::unfinished::{EarlierProgram, MAX_EARLIER_PROGRAMS, RUN_MARK};

    /// `/proc` shows each program's starting environment.
    pub(super) const SEARCHABLE: bool = true;

    /// How far up a program's parents are followed.
    const MAX_DEPTH: usize = 64;
    /// A program's environment is read only this far.
    const MAX_ENVIRONMENT: u64 = 1024 * 1024;
    const MAX_ARGUMENTS: u64 = 16 * 1024;

    /// One program as `/proc` shows it.
    struct Seen {
        parent: u32,
        /// The session it is in: a program that left the session of the one shown
        /// (a server that detached itself, as tmux's or gpg-agent do) is not its
        /// work, and is never stopped with it.
        session: u32,
        started: u64,
        mark: Option<String>,
    }

    fn read_limited(path: &Path, limit: u64) -> Option<Vec<u8>> {
        use std::io::Read as _;
        let mut bytes = Vec::new();
        std::fs::File::open(path)
            .ok()?
            .take(limit)
            .read_to_end(&mut bytes)
            .ok()?;
        Some(bytes)
    }

    /// Parent, session and start time, from `stat`: the fields after the name in
    /// brackets, which may itself hold any character.
    fn stat(pid: u32) -> Option<(u32, u32, u64)> {
        let text = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let fields: Vec<&str> = text
            .get(text.rfind(')')? + 1..)?
            .split_whitespace()
            .collect();
        // Field 4 is the parent, field 6 the session and field 22 the start time;
        // `fields[0]` is field 3.
        Some((
            fields.get(1)?.parse().ok()?,
            fields.get(3)?.parse().ok()?,
            fields.get(19)?.parse().ok()?,
        ))
    }

    /// The mark in a program's starting environment. Only the person's own programs
    /// can be read.
    fn mark(pid: u32) -> Option<String> {
        let environment = read_limited(
            &PathBuf::from(format!("/proc/{pid}/environ")),
            MAX_ENVIRONMENT,
        )?;
        let wanted = format!("{RUN_MARK}=");
        environment
            .split(|byte| *byte == 0)
            .find_map(|entry| entry.strip_prefix(wanted.as_bytes()))
            .and_then(|value| String::from_utf8(value.to_vec()).ok())
    }

    fn seen(pid: u32) -> Option<Seen> {
        let (parent, session, started) = stat(pid)?;
        Some(Seen {
            parent,
            session,
            started,
            mark: mark(pid),
        })
    }

    fn executable(pid: u32) -> Option<PathBuf> {
        std::fs::read_link(format!("/proc/{pid}/exe")).ok()
    }

    fn every_pid() -> Vec<u32> {
        std::fs::read_dir("/proc")
            .map(|entries| {
                entries
                    .flatten()
                    .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Whether `pid` runs Sovra: this very program, or any build or copy of it,
    /// which an agent may have started (`cargo xtask dev`, an installed release).
    fn is_sovra(pid: u32, own_exe: Option<&Path>) -> bool {
        let Some(exe) = executable(pid) else {
            return false;
        };
        if own_exe == Some(exe.as_path()) {
            return true;
        }
        exe.file_name()
            .and_then(|name| name.to_str())
            .map(|name| name.trim_end_matches(" (deleted)").to_ascii_lowercase())
            .is_some_and(|name| name == "sovra" || name == "sovra.exe")
    }

    /// Whether `pid` is this Sovra, any running Sovra, or was started by one: such a
    /// program belongs to a run that is alive.
    fn under_live_sovra(pid: u32, own: u32, own_exe: Option<&Path>) -> bool {
        let mut at = pid;
        for _ in 0..MAX_DEPTH {
            if at == own || is_sovra(at, own_exe) {
                return true;
            }
            match stat(at) {
                Some((parent, ..)) if parent > 1 => at = parent,
                _ => return false,
            }
        }
        true
    }

    /// The programs carrying one of `marks`, with the ones they started inside each.
    /// Whatever has a running Sovra below it is left out too: stopping it could stop
    /// that Sovra and its agents.
    fn marked(marks: &[String]) -> BTreeMap<u32, Seen> {
        let own = std::process::id();
        let own_exe = executable(own);
        // What started this Sovra, or any other running one, must never be taken
        // for a leftover.
        let pids = every_pid();
        let mut above_sovra = BTreeSet::new();
        for start in pids
            .iter()
            .copied()
            .filter(|pid| *pid == own || is_sovra(*pid, own_exe.as_deref()))
        {
            let mut at = start;
            for _ in 0..MAX_DEPTH {
                if !above_sovra.insert(at) {
                    break;
                }
                match stat(at) {
                    Some((parent, ..)) if parent > 1 => at = parent,
                    _ => break,
                }
            }
        }
        pids.into_iter()
            .filter(|pid| !above_sovra.contains(pid))
            .filter_map(|pid| Some((pid, seen(pid)?)))
            .filter(|(_, seen)| seen.mark.as_ref().is_some_and(|mark| marks.contains(mark)))
            .filter(|(pid, _)| !under_live_sovra(*pid, own, own_exe.as_deref()))
            .collect()
    }

    fn name(pid: u32) -> String {
        let arguments: Vec<String> = read_limited(
            &PathBuf::from(format!("/proc/{pid}/cmdline")),
            MAX_ARGUMENTS,
        )
        .unwrap_or_default()
        .split(|byte| *byte == 0)
        .filter(|word| !word.is_empty())
        .map(|word| String::from_utf8_lossy(word).into_owned())
        .collect();
        EarlierProgram::name_of(&arguments)
    }

    /// The marked programs whose parent is not marked: what the person is shown.
    /// `None` when `/proc` cannot be read at all.
    pub(super) fn find(marks: &[String]) -> Option<Vec<EarlierProgram>> {
        if marks.is_empty() {
            return Some(Vec::new());
        }
        std::fs::metadata("/proc/self/stat").ok()?;
        let found = marked(marks);
        Some(
            found
                .iter()
                .filter(|(_, seen)| !found.contains_key(&seen.parent))
                .take(MAX_EARLIER_PROGRAMS)
                .map(|(pid, seen)| EarlierProgram {
                    pid: *pid,
                    started: seen.started,
                    name: name(*pid),
                })
                .collect(),
        )
    }

    /// Signals each of `programs` still there as shown, and every marked program
    /// below it in its session; with `None` only counts them. Returns how many there
    /// were.
    pub(super) fn signal(
        marks: &[String],
        programs: &[EarlierProgram],
        how: Option<super::StopMode>,
    ) -> Result<usize, String> {
        use nix::sys::signal::{Signal, kill};
        let found = marked(marks);
        let shown: Vec<u32> = programs
            .iter()
            .filter(|program| {
                found
                    .get(&program.pid)
                    .is_some_and(|seen| seen.started == program.started)
            })
            .map(|program| program.pid)
            .collect();
        // Each marked program whose parents lead to one that was shown, in that
        // one's session.
        let below = |pid: u32| {
            let Some(session) = found.get(&pid).map(|seen| seen.session) else {
                return false;
            };
            let mut at = pid;
            for _ in 0..MAX_DEPTH {
                if shown.contains(&at) {
                    return found.get(&at).is_some_and(|top| top.session == session);
                }
                match found.get(&at) {
                    Some(seen) => at = seen.parent,
                    None => return false,
                }
            }
            false
        };
        let mut signalled = 0;
        for (pid, seen) in &found {
            if !below(*pid) {
                continue;
            }
            // Checked once more just before: still marked, still the same start.
            let same = self::seen(*pid).is_some_and(|now| {
                now.started == seen.started && now.mark == seen.mark && now.mark.is_some()
            });
            let Ok(raw) = i32::try_from(*pid) else {
                continue;
            };
            if !same {
                continue;
            }
            let Some(mode) = how else {
                signalled += 1;
                continue;
            };
            let signal = match mode {
                super::StopMode::Request => Signal::SIGTERM,
                super::StopMode::Force => Signal::SIGKILL,
            };
            match kill(nix::unistd::Pid::from_raw(raw), signal) {
                Ok(()) => signalled += 1,
                Err(nix::errno::Errno::ESRCH) => {}
                Err(error) => {
                    return Err(format!(
                        "A program from the earlier run could not be stopped ({error})."
                    ));
                }
            }
        }
        Ok(signalled)
    }
}

#[cfg(not(target_os = "linux"))]
mod linux {
    use sovra_core::code::unfinished::EarlierProgram;

    pub(super) const SEARCHABLE: bool = false;

    /// Other systems give no way to read another program's environment.
    pub(super) fn find(_marks: &[String]) -> Option<Vec<EarlierProgram>> {
        None
    }

    pub(super) fn signal(
        _marks: &[String],
        _programs: &[EarlierProgram],
        _how: Option<super::StopMode>,
    ) -> Result<usize, String> {
        Err("Sovra can't stop programs from an earlier run on this computer.".into())
    }
}

#[cfg(all(test, target_os = "linux"))]
#[path = "leftovers_tests.rs"]
mod tests;
