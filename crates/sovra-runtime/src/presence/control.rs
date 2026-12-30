//! `sovra --status`, `sovra --show` and `sovra --stop-agents`: what a terminal, a
//! status bar or a script may ask of the running copy. None of them starts Sovra.

use std::io::{BufRead, Write};
use std::path::Path;

use sovra_core::residency::Residency;

use super::{PresenceError, Running, show, status, stop};

pub const CONTROL_USAGE: &str = "Usage: sovra --status [--json] | --show | --stop-agents [--yes]\n\
--status prints one line about the running Sovra, or one JSON object with --json.\n\
--show opens the window of a Sovra that is running.\n\
--stop-agents lists what would stop, asks, saves and quits Sovra; --yes does not ask.\n\
Exits 0 when done, 1 when Sovra is not running, 2 on a usage error, 3 when Sovra does not \
answer, 4 when you said no.";

const NOT_RUNNING: u8 = 1;
const USAGE: u8 = 2;
const SILENT: u8 = 3;
const DECLINED: u8 = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlRequest {
    Status { json: bool },
    Show,
    StopAgents { yes: bool },
}

impl ControlRequest {
    /// `None` when the first argument is not one of these words.
    pub fn parse<'a>(
        mut args: impl Iterator<Item = &'a str>,
    ) -> Option<Result<Self, &'static str>> {
        let word = args.next()?;
        let option = args.next();
        let request = match (word, option) {
            ("--status", None) => Ok(Self::Status { json: false }),
            ("--status", Some("--json")) => Ok(Self::Status { json: true }),
            ("--show", None) => Ok(Self::Show),
            ("--stop-agents", None) => Ok(Self::StopAgents { yes: false }),
            ("--stop-agents", Some("--yes")) => Ok(Self::StopAgents { yes: true }),
            ("--status" | "--show" | "--stop-agents", Some(_)) => Err(CONTROL_USAGE),
            _ => return None,
        };
        Some(if args.next().is_some() {
            Err(CONTROL_USAGE)
        } else {
            request
        })
    }
}

/// Runs one request and returns the exit code. `answers` is where a yes can be typed;
/// `None` when nobody is there to ask. Blocking.
pub fn run_control(
    request: ControlRequest,
    directory: &Path,
    answers: Option<&mut dyn BufRead>,
    out: &mut dyn Write,
) -> std::io::Result<u8> {
    let running = match request {
        ControlRequest::Show => show(directory),
        ControlRequest::Status { .. } | ControlRequest::StopAgents { .. } => status(directory),
    };
    let copy = match running {
        Ok(Running::Yes(copy)) => copy,
        Ok(Running::No) => {
            writeln!(out, "Sovra is not running.")?;
            return Ok(NOT_RUNNING);
        }
        Ok(Running::Silent) => {
            writeln!(
                out,
                "Sovra is running but does not answer. Open Sovra to try again or to stop it."
            )?;
            return Ok(SILENT);
        }
        Err(error) => return failed(&error, out),
    };
    match request {
        ControlRequest::Status { json: true } => {
            let copy = serde_json::to_string(&copy).map_err(std::io::Error::other)?;
            writeln!(out, "{copy}")?;
        }
        ControlRequest::Status { json: false } => writeln!(out, "{}", copy.line())?,
        ControlRequest::Show if copy.stopping => writeln!(out, "{}", copy.line())?,
        ControlRequest::Show => writeln!(out, "Sovra's window is open.")?,
        ControlRequest::StopAgents { yes } => {
            write!(out, "{}", quitting_words(&copy.running))?;
            if !yes {
                let Some(answers) = answers else {
                    writeln!(
                        out,
                        "Nothing was stopped. Add --yes to stop without asking."
                    )?;
                    return Ok(USAGE);
                };
                write!(out, "Quit Sovra? [y/N] ")?;
                out.flush()?;
                let mut answer = String::new();
                answers.read_line(&mut answer)?;
                if !matches!(answer.trim().to_lowercase().as_str(), "y" | "yes") {
                    writeln!(out, "Nothing was stopped.")?;
                    return Ok(DECLINED);
                }
            }
            writeln!(out, "Saving your work…")?;
            out.flush()?;
            match stop(directory) {
                Ok(_) => writeln!(out, "Sovra has quit.")?,
                Err(error) => return failed(&error, out),
            }
        }
    }
    Ok(0)
}

fn failed(error: &PresenceError, out: &mut dyn Write) -> std::io::Result<u8> {
    writeln!(out, "{error}")?;
    Ok(SILENT)
}

/// What quitting does to what is running: what stops, and what goes on when
/// Sovra is opened again.
pub(super) fn quitting_words(running: &Residency) -> String {
    if !running.stays() {
        return "Nothing is running. Sovra itself will quit.\n".to_owned();
    }
    let mut words = "Sovra will quit.\n".to_owned();
    for (title, lines) in [
        ("This will stop:", running.will_stop()),
        (
            "This goes on when Sovra is opened again:",
            running.will_go_on(),
        ),
    ] {
        if lines.is_empty() {
            continue;
        }
        words.push_str(title);
        words.push('\n');
        for line in lines {
            words.push_str("  - ");
            words.push_str(&line);
            words.push('\n');
        }
    }
    words
}
