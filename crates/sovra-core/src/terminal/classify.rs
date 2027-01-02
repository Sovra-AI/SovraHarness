//! What a simple command does: read-only, able to run other code, risky, and
//! which "always allow" rule fits it.
//!
//! The lists are deliberately short and conservative. A command missing from
//! them simply asks; a command wrongly added would run unasked, so additions
//! need a reason.

use serde::{Deserialize, Serialize};

use super::HostOs;
use super::parse::{Joiner, Redirect, SimpleCommand, Word, analyse_for, is_wrapper};

/// Plain-English warnings shown on the approval card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Risk {
    /// Removes files or folders.
    DeletesFiles,
    /// Asks for administrator rights.
    NeedsAdmin,
    /// Downloads something and runs it straight away.
    RunsDownloadedCode,
    /// Installs or removes software.
    InstallsSoftware,
    /// Changes computer settings, permissions or running programs.
    ChangesSystem,
    /// Runs another program, script or code passed to it.
    RunsOtherCode,
    /// Talks to the internet or another computer.
    UsesNetwork,
    /// Creates or changes files.
    ChangesFiles,
    /// Keeps running after the command returns.
    RunsInBackground,
    /// Sovra could not fully read the command.
    HardToCheck,
}

impl Risk {
    /// Short label for the approval card.
    pub fn label(self) -> &'static str {
        match self {
            Self::DeletesFiles => "Deletes files",
            Self::NeedsAdmin => "Needs administrator rights",
            Self::RunsDownloadedCode => "Runs something it downloads",
            Self::InstallsSoftware => "Installs or removes software",
            Self::ChangesSystem => "Changes computer settings",
            Self::RunsOtherCode => "Runs other programs or code",
            Self::UsesNetwork => "Uses the internet",
            Self::ChangesFiles => "Creates or changes files",
            Self::RunsInBackground => "Keeps running in the background",
            Self::HardToCheck => "Sovra can't fully check this",
        }
    }

    /// Whether the card should colour this as a danger rather than a note.
    pub fn is_serious(self) -> bool {
        matches!(
            self,
            Self::DeletesFiles
                | Self::NeedsAdmin
                | Self::RunsDownloadedCode
                | Self::ChangesSystem
                | Self::HardToCheck
        )
    }
}

fn arg_texts(command: &SimpleCommand) -> impl Iterator<Item = &str> {
    command.args().iter().map(|word| word.text.as_str())
}

/// Whether any argument is one of `flags`: the exact word, `flag=value`, or for a
/// long option any shortened spelling of it (GNU tools and git accept `--out` for
/// `--output`). An ambiguous abbreviation counts, which only ever asks more.
fn any_arg(command: &SimpleCommand, flags: &[&str]) -> bool {
    flags.iter().any(|flag| {
        command.has_arg(flag)
            || (flag.starts_with("--") && arg_texts(command).any(|arg| abbreviates(arg, flag)))
    })
}

fn abbreviates(arg: &str, flag: &str) -> bool {
    let name = arg.split_once('=').map_or(arg, |(name, _)| name);
    name.len() > 2 && name.starts_with("--") && flag.starts_with(name)
}

/// Arguments that are operands rather than options: a lone `-` (standard input or
/// output) counts, and so does everything after `--`.
fn operand_count(command: &SimpleCommand) -> usize {
    let mut after_separator = false;
    arg_texts(command)
        .filter(|arg| {
            if after_separator {
                return true;
            }
            if *arg == "--" {
                after_separator = true;
                return false;
            }
            *arg == "-" || !arg.starts_with('-')
        })
        .count()
}

/// A static word a shell builtin may evaluate as arithmetic, where a subscript or
/// substitution inside it runs a command (`printf -v 'a[$(cmd)]'`).
fn hides_code(word: &Word) -> bool {
    !word.dynamic && (word.text.contains(['[', '`']) || word.text.contains("$("))
}

/// Single-dash short-flag bundles such as `-rf` contain `letter`.
fn has_short_flag(command: &SimpleCommand, letter: char) -> bool {
    arg_texts(command).any(|arg| {
        arg.strip_prefix('-')
            .is_some_and(|rest| !rest.starts_with('-') && rest.contains(letter))
    })
}

fn subcommand(command: &SimpleCommand) -> Option<&str> {
    command.first_operand().map(|word| word.text.as_str())
}

/// Git options written before the subcommand that take their value as the next word.
const GIT_VALUE_OPTIONS: &[&str] = &[
    "-C",
    "-c",
    "--git-dir",
    "--work-tree",
    "--namespace",
    "--exec-path",
    "--super-prefix",
    "--config-env",
    "--attr-source",
];

/// Git's subcommand and the arguments after it, skipping global options such as
/// `-C dir` so `git -C . push --force` is still read as a push.
fn git_parts(command: &SimpleCommand) -> Option<(&str, &[Word])> {
    let args = command.args();
    let mut at = 0;
    while let Some(word) = args.get(at) {
        if !word.text.starts_with('-') {
            return Some((word.text.as_str(), &args[at + 1..]));
        }
        at += if GIT_VALUE_OPTIONS.contains(&word.text.as_str()) {
            2
        } else {
            1
        };
    }
    None
}

/// Shells, interpreters and launchers whose arguments are themselves a command.
const LAUNCHERS: &[&str] = &[
    "sh",
    "bash",
    "zsh",
    "dash",
    "ksh",
    "fish",
    "csh",
    "tcsh",
    "pwsh",
    "powershell",
    "cmd",
    "eval",
    "exec",
    "source",
    ".",
    "sudo",
    "doas",
    "su",
    "runas",
    "env",
    "xargs",
    "watch",
    "setsid",
    "ionice",
    "flock",
    "chroot",
    "unshare",
    "nsenter",
    "ssh",
    "parallel",
    "strace",
    "ltrace",
    "gdb",
    "lldb",
    "script",
    "expect",
    "at",
    "batch",
    "crontab",
    "systemd-run",
    "osascript",
    "start",
    "invoke-expression",
    "iex",
    "start-process",
    "awk",
    "gawk",
    "mawk",
    "nawk",
    "busybox",
    "nix-shell",
    "direnv",
    "devbox",
    "mise",
    "asdf",
    "taskset",
    "chrt",
    "pkexec",
    "tmux",
    "screen",
    "runuser",
    "gosu",
    "fakeroot",
    "firejail",
    "bwrap",
    "caffeinate",
    "setarch",
    "numactl",
    "xvfb-run",
    "dbus-run-session",
    "systemd-inhibit",
    "wsl",
    "forfiles",
    "call",
];

/// Shells: with no script or command to read they take their code from input.
const SHELLS: &[&str] = &[
    "sh",
    "bash",
    "zsh",
    "dash",
    "ksh",
    "fish",
    "csh",
    "tcsh",
    "pwsh",
    "powershell",
    "cmd",
];

/// Launchers whose argument is code in a language Sovra does not read.
const OTHER_LANGUAGE_LAUNCHERS: &[&str] = &["osascript", "gdb", "lldb", "expect"];

const AWK: &[&str] = &["awk", "gawk", "mawk", "nawk"];

/// Language runtimes: running a named script can be remembered, inline code cannot.
const INTERPRETERS: &[&str] = &[
    "python", "python3", "py", "node", "deno", "bun", "ruby", "perl", "php", "lua", "rscript",
    "julia", "tclsh",
];

/// Programs that delete or are hard to undo: always asked, never remembered.
const DESTRUCTIVE: &[&str] = &[
    "rm",
    "rmdir",
    "shred",
    "unlink",
    "dd",
    "mkfs",
    "fdisk",
    "sfdisk",
    "parted",
    "wipefs",
    "diskutil",
    "format",
    "del",
    "erase",
    "rd",
    "remove-item",
    "ri",
    "kill",
    "killall",
    "pkill",
    "taskkill",
    "stop-process",
    "shutdown",
    "reboot",
    "halt",
    "poweroff",
    "restart-computer",
    "stop-computer",
    "chmod",
    "chown",
    "chgrp",
    "chattr",
    "icacls",
    "takeown",
    "reg",
    "bcdedit",
    "truncate",
];

/// Whether the command can run arbitrary other code, or is destructive enough that no
/// saved rule or read-only shortcut may approve it.
pub fn always_asks(command: &SimpleCommand) -> bool {
    let name = command.program_name();
    let name = name.as_str();
    if LAUNCHERS.contains(&name) || DESTRUCTIVE.contains(&name) || name.starts_with("mkfs.") {
        return true;
    }
    // A wrapper still in the program position could not be unwrapped (`timeout $T
    // rm …`, `command -x …`), so the program it runs was never checked.
    if is_wrapper(name) {
        return !is_command_lookup(command);
    }
    if INTERPRETERS.contains(&name) {
        return interpreter_rule(command).is_none();
    }
    match name {
        "find" => any_arg(
            command,
            &[
                "-exec",
                "-execdir",
                "-ok",
                "-okdir",
                "-delete",
                "-fprint",
                "-fprint0",
                "-fprintf",
                "-fls",
                "-files0-from",
            ],
        ),
        // Global options before the subcommand (`-c`, `-C`, `--git-dir`) can make git run
        // configured programs or act on another repository.
        "git" => {
            command
                .args()
                .first()
                .is_some_and(|word| word.text.starts_with('-'))
                || git_is_destructive(command)
        }
        "rg" => any_arg(command, &["--pre", "--hostname-bin"]),
        "sort" => any_arg(command, &["--compress-program"]),
        "tar" => any_arg(
            command,
            &[
                "--to-command",
                "--use-compress-program",
                "--checkpoint-action",
                "-I",
            ],
        ),
        // sed's `e` command runs programs and `w` writes files from inside the script
        // text, which a prefix rule cannot see.
        "sed" | "gsed" => true,
        "curl" | "wget" => any_arg(command, &["-K", "--config"]),
        _ => false,
    }
}

/// `command -v name` / `command -V name`: looks a program up, runs nothing.
fn is_command_lookup(command: &SimpleCommand) -> bool {
    command.program_name() == "command"
        && matches!(
            command.args().first().map(|word| word.text.as_str()),
            Some("-v" | "-V")
        )
        && command
            .args()
            .iter()
            .skip(1)
            .all(|word| !word.text.starts_with('-') && !word.dynamic && !word.glob)
}

/// Git commands that throw work away or rewrite what others see: forced and
/// deleting pushes, discarding changes, deleting branches, stashes and history.
fn git_is_destructive(command: &SimpleCommand) -> bool {
    let Some((sub, rest)) = git_parts(command) else {
        return false;
    };
    let texts = || rest.iter().map(|word| word.text.as_str());
    let short = |letters: &[char]| {
        texts().any(|arg| {
            arg.strip_prefix('-')
                .is_some_and(|rest| !rest.starts_with('-') && rest.contains(letters))
        })
    };
    let long = |flags: &[&str]| {
        texts().any(|arg| {
            flags.iter().any(|flag| {
                arg == *flag
                    || arg
                        .strip_prefix(flag)
                        .is_some_and(|rest| rest.starts_with('='))
                    || abbreviates(arg, flag)
            })
        })
    };
    let operands = || texts().filter(|arg| !arg.starts_with('-'));
    match sub {
        "push" => {
            short(&['f', 'd'])
                || long(&["--force", "--mirror", "--delete", "--prune"])
                // `--force-with-lease`, `--force-if-includes`.
                || texts().any(|arg| arg.starts_with("--force"))
                // `+main` forces one branch; `:main` deletes it.
                || operands().any(|arg| arg.starts_with(['+', ':']))
        }
        "reset" => long(&["--hard", "--merge", "--keep"]),
        "clean" => short(&['f']) || long(&["--force"]),
        "branch" => short(&['d', 'D', 'M', 'f']) || long(&["--delete", "--force"]),
        // Naming files (after `--`, `.`, or a commit and a file) overwrites them
        // with the saved version; switching branch keeps uncommitted work.
        "checkout" => {
            short(&['f'])
                || long(&["--force"])
                || texts().any(|arg| arg == "--")
                || operands().any(|arg| arg == ".")
                || (operands().count() >= 2
                    && !short(&['b', 'B', 't'])
                    && !long(&["--orphan", "--track", "--detach"]))
        }
        // Only un-staging (`--staged` alone) keeps the file's content.
        "restore" => {
            let staged = short(&['S']) || long(&["--staged"]);
            let worktree = short(&['W']) || long(&["--worktree"]);
            !staged || worktree
        }
        "switch" => short(&['f', 'C']) || long(&["--force", "--discard-changes", "--force-create"]),
        "stash" => matches!(operands().next(), Some("drop" | "clear")),
        "update-ref" => short(&['d']) || long(&["--delete", "--stdin"]),
        "gc" => texts().any(|arg| arg.starts_with("--prune")),
        "prune" | "filter-branch" | "filter-repo" => true,
        "worktree" => matches!(operands().next(), Some("remove" | "prune")),
        "reflog" => matches!(operands().next(), Some("expire" | "delete" | "drop")),
        "tag" => short(&['d', 'f']) || long(&["--delete", "--force"]),
        _ => false,
    }
}

/// Whether an interpreter is only asked about itself (`python --version`).
fn is_version_query(command: &SimpleCommand) -> bool {
    matches!(
        command.args(),
        [only] if matches!(only.text.as_str(), "--version" | "-V" | "-v" | "--help" | "-h")
    )
}

/// The rule for an interpreter running a script or module (`python3 manage.py`,
/// `python -m pytest`); `None` for inline code (`-c`, `-e`, `--eval`) or a bare REPL.
fn interpreter_rule(command: &SimpleCommand) -> Option<Vec<String>> {
    let program = command.program().to_owned();
    let name = command.program_name();
    let mut args = command.args().iter();
    match args.next() {
        // `deno eval '<code>'`, `bun repl`: inline code under a subcommand's name.
        Some(word)
            if matches!(name.as_str(), "deno" | "bun")
                && matches!(word.text.as_str(), "eval" | "repl") =>
        {
            None
        }
        Some(word) if word.text == "-m" => {
            let module = args.next().filter(|word| plain_word(word))?;
            Some(vec![program, word.text.clone(), module.text.clone()])
        }
        Some(word) if !word.text.starts_with('-') && !word.dynamic && !word.glob => {
            Some(vec![program, word.text.clone()])
        }
        _ => None,
    }
}

/// A subcommand-like word: `test`, `run`, `build:prod`, `fmt`.
fn plain_word(word: &Word) -> bool {
    !word.dynamic
        && !word.glob
        && word.text.len() <= 40
        && word
            .text
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic())
        && word
            .text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':' | '.'))
        && !word.text.contains("..")
}

/// The words of the "always allow" rule that fits this command, or `None` when it
/// must be asked every time.
pub fn suggested_rule(command: &SimpleCommand) -> Option<Vec<String>> {
    // A rule names a program, never a file the shell writes for it: remembering
    // `echo` after `echo done > build.log` would approve `echo … >> ~/.zshrc`.
    if always_asks(command) || command.program().is_empty() || command.writes_by_redirect() {
        return None;
    }
    let name = command.program_name();
    if INTERPRETERS.contains(&name.as_str()) {
        return interpreter_rule(command);
    }
    let mut words = vec![command.program().to_owned()];
    if let Some(next) = command.args().first().filter(|word| plain_word(word)) {
        // `npm test`, `cargo build`, `git log`: the subcommand decides what runs.
        // For file-taking programs (`cat notes.txt`) the operand is just data, so
        // remember the program alone.
        if takes_subcommand(&name) || !looks_like_path(&next.text) {
            words.push(next.text.clone());
        }
    }
    Some(words)
}

fn looks_like_path(text: &str) -> bool {
    text.contains(['/', '\\', '.'])
}

/// Programs whose first word is a subcommand even when it contains a dot.
fn takes_subcommand(name: &str) -> bool {
    matches!(
        name,
        "npm"
            | "pnpm"
            | "yarn"
            | "bun"
            | "cargo"
            | "git"
            | "go"
            | "dotnet"
            | "make"
            | "just"
            | "docker"
            | "kubectl"
            | "gradle"
            | "mvn"
            | "rake"
            | "uv"
            | "poetry"
            | "pip"
            | "pip3"
            | "brew"
            | "apt"
            | "winget"
            | "npx"
            | "pnpx"
            | "bunx"
            | "uvx"
    )
}

/// Programs that only read: they run without asking when nothing else in the
/// command needs approval.
const READ_ONLY: &[&str] = &[
    "ls",
    "dir",
    "pwd",
    "echo",
    "printf",
    "cat",
    "head",
    "tail",
    "wc",
    "which",
    "where",
    "whoami",
    "hostname",
    "uname",
    "date",
    "id",
    "df",
    "du",
    "stat",
    "tree",
    "diff",
    "cmp",
    "grep",
    "egrep",
    "fgrep",
    "rg",
    "basename",
    "dirname",
    "realpath",
    "readlink",
    "true",
    "false",
    "test",
    "type",
    "cd",
    "uniq",
    "cut",
    "tr",
    "nl",
    "column",
    "less",
    "more",
    "sleep",
    "get-childitem",
    "gci",
    "get-content",
    "gc",
    "get-location",
    "gl",
    "select-string",
    "sls",
    "get-command",
    "gcm",
    "test-path",
    "resolve-path",
    "measure-object",
    "get-date",
    "get-item",
    "gi",
];

/// Whether this simple command only reads, so it can run without asking.
pub fn is_read_only(command: &SimpleCommand) -> bool {
    if always_asks(command) || command.writes_by_redirect() || !command.assignments.is_empty() {
        return false;
    }
    let name = command.program_name();
    let name = name.as_str();
    // A typed path (`./ls`) could be any program wearing a familiar name.
    if command.program().contains(['/', '\\']) {
        return false;
    }
    if READ_ONLY.contains(&name) {
        return match name {
            // These never finish when following a file, so they must be approved.
            "tail" | "less" | "more" => !any_arg(command, &["-f", "-F", "--follow"]),
            // A second operand is the file `uniq` writes.
            "uniq" => operand_count(command) <= 1,
            "tree" => !arg_texts(command).any(|arg| arg.starts_with("-o")),
            // `-v NAME` assigns, and the shell evaluates a subscript in NAME. zsh
            // also evaluates the arguments of number formats.
            "printf" => {
                !arg_texts(command).any(|arg| arg.starts_with("-v"))
                    && !command.args().iter().skip(1).any(hides_code)
            }
            // `-v`/`-R` and number comparisons evaluate their operand.
            "test" => !any_arg(command, &["-v", "-R"]) && !command.args().iter().any(hides_code),
            "date" => {
                !any_arg(command, &["--set"])
                    && !arg_texts(command)
                        .any(|arg| arg.starts_with("-s") && !arg.starts_with("--"))
            }
            "hostname" => {
                operand_count(command) == 0 && !any_arg(command, &["-F", "--file", "-b", "--boot"])
            }
            _ => true,
        };
    }
    match name {
        "find" => !command
            .args()
            .iter()
            .any(|word| word.glob && !word.text.starts_with('-')),
        // `-o file`, `-ofile`, `-uo file` and `--output` all write a file.
        "sort" => !has_short_flag(command, 'o') && !any_arg(command, &["--output"]),
        "file" => !any_arg(
            command,
            &[
                "-m",
                "--magic-file",
                "-f",
                "--files-from",
                "-C",
                "--compile",
            ],
        ),
        "git" => git_is_read_only(command),
        // Looking a program up runs nothing.
        "command" => is_command_lookup(command),
        _ => false,
    }
}

fn git_is_read_only(command: &SimpleCommand) -> bool {
    if any_arg(command, &["--output", "-o", "--ext-diff"]) {
        return false;
    }
    match subcommand(command) {
        Some(
            "status" | "log" | "diff" | "show" | "rev-parse" | "ls-files" | "blame" | "describe"
            | "shortlog" | "whatchanged" | "cat-file",
        ) => true,
        // `git reflog expire` and `delete` throw recovery data away.
        Some("reflog") => command
            .args()
            .get(1)
            .is_none_or(|word| word.text == "show" || word.text.starts_with('-')),
        // `-O<cmd>` opens the matching files in a program of the caller's choice.
        Some("grep") => {
            !arg_texts(command).any(|arg| arg.starts_with("-O"))
                && !any_arg(command, &["--open-files-in-pager"])
        }
        // Listing only: `git branch -d x` / `git remote add` change things.
        Some("branch") => command.args().iter().skip(1).all(|word| {
            matches!(
                word.text.as_str(),
                "-a" | "-r" | "-v" | "-vv" | "--list" | "--all" | "--show-current"
            )
        }),
        Some("remote") => command
            .args()
            .iter()
            .skip(1)
            .all(|word| matches!(word.text.as_str(), "-v" | "--verbose")),
        _ => false,
    }
}

/// What a launcher (`sh -c`, `xargs`, `env`, `find -exec`, …) would run, as far as
/// its words show.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Launched {
    /// Commands that may start at one of the launcher's words. Launchers take
    /// options Sovra does not know, so every plausible start is listed: checking
    /// one that is really an option's value only ever asks more.
    pub commands: Vec<SimpleCommand>,
    /// Arguments that are whole command lines (`sh -c 'a && b'`, `eval "…"`).
    pub lines: Vec<String>,
    /// Part of what runs cannot be read: a variable, input from a pipe, or code in
    /// another language.
    pub unknown: bool,
}

/// What `command` hands on to another program. Empty for an ordinary command.
pub fn launched(command: &SimpleCommand) -> Launched {
    let name = command.program_name();
    let name = name.as_str();
    let args = command.args();
    let mut found = Launched::default();
    let start = if LAUNCHERS.contains(&name) || is_wrapper(name) {
        if is_command_lookup(command) {
            return found;
        }
        0
    } else if name == "find" {
        let Some(exec) = args
            .iter()
            .position(|word| matches!(word.text.as_str(), "-exec" | "-execdir" | "-ok" | "-okdir"))
        else {
            return found;
        };
        exec + 1
    } else {
        // Inline code (`python -c …`) or code read from input.
        found.unknown = INTERPRETERS.contains(&name)
            && interpreter_rule(command).is_none()
            && !is_version_query(command);
        return found;
    };
    if AWK.contains(&name) {
        // An awk program is not a shell command; only its ways out are.
        found.unknown = args.iter().any(|word| {
            word.dynamic
                || ["system", "getline", "|", ">"]
                    .iter()
                    .any(|escape| word.text.contains(escape))
        }) || any_arg(
            command,
            &[
                "-f",
                "--file",
                "-i",
                "--include",
                "-l",
                "--load",
                "-E",
                "--exec",
            ],
        );
        return found;
    }
    if OTHER_LANGUAGE_LAUNCHERS.contains(&name) {
        found.unknown = true;
        return found;
    }
    for (index, word) in args.iter().enumerate().skip(start) {
        if word.dynamic {
            found.unknown = true;
        } else if word
            .text
            .contains(|c: char| c.is_whitespace() || ";|&<>$`(".contains(c))
        {
            found.lines.push(word.text.clone());
        } else if !word.text.starts_with('-') && !word.text.contains('=') {
            found.commands.push(SimpleCommand {
                assignments: Vec::new(),
                wrappers: Vec::new(),
                words: args[index..].to_vec(),
                redirects: Vec::new(),
                joiner: Joiner::Sequence,
                source: args[index..]
                    .iter()
                    .map(|word| word.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" "),
            });
        }
    }
    if SHELLS.contains(&name) {
        let encoded = matches!(name, "pwsh" | "powershell")
            && arg_texts(command).any(|arg| arg.to_ascii_lowercase().starts_with("-e"));
        // No script and no command text: the code comes from input.
        if encoded || (found.commands.is_empty() && found.lines.is_empty()) {
            found.unknown = true;
        }
    }
    found
}

/// How deep command lines inside command lines are followed (`sh -c "sh -c '…'"`).
const MAX_LAUNCH_DEPTH: usize = 3;

/// The plain-English warnings for one simple command, including what a launcher in
/// it goes on to run: `xargs rm` deletes files just as `rm` does.
pub(crate) fn risks(command: &SimpleCommand, os: HostOs, out: &mut Vec<Risk>) {
    launch_risks(command, os, out, 0);
}

fn launch_risks(command: &SimpleCommand, os: HostOs, out: &mut Vec<Risk>, depth: usize) {
    direct_risks(command, out);
    let found = launched(command);
    let mut unknown = found.unknown;
    for inner in &found.commands {
        direct_risks(inner, out);
    }
    for line in &found.lines {
        if depth >= MAX_LAUNCH_DEPTH {
            unknown = true;
            continue;
        }
        let analysis = analyse_for(line, os);
        unknown |= !analysis.is_clear();
        for inner in &analysis.commands {
            launch_risks(inner, os, out, depth + 1);
        }
        if pipes_download_into_code(&analysis.commands) && !out.contains(&Risk::RunsDownloadedCode)
        {
            out.push(Risk::RunsDownloadedCode);
        }
    }
    if unknown && !out.contains(&Risk::HardToCheck) {
        out.push(Risk::HardToCheck);
    }
}

/// The warnings a command earns by its own program and arguments.
fn direct_risks(command: &SimpleCommand, out: &mut Vec<Risk>) {
    let name = command.program_name();
    let name = name.as_str();
    let mut add = |risk: Risk| {
        if !out.contains(&risk) {
            out.push(risk);
        }
    };
    if command.writes_by_redirect() {
        add(Risk::ChangesFiles);
    }
    if command
        .redirects
        .iter()
        .any(|redirect| matches!(redirect, Redirect::Write(target) if target.starts_with('/') || target.starts_with('~')))
    {
        add(Risk::ChangesSystem);
    }
    match name {
        "rm" | "rmdir" | "shred" | "unlink" | "del" | "erase" | "rd" | "remove-item" | "ri"
        | "truncate" => add(Risk::DeletesFiles),
        "dd" | "fdisk" | "sfdisk" | "parted" | "wipefs" | "diskutil" | "format" => {
            add(Risk::DeletesFiles);
            add(Risk::ChangesSystem);
        }
        "sudo" | "doas" | "su" | "runas" => add(Risk::NeedsAdmin),
        "kill"
        | "killall"
        | "pkill"
        | "taskkill"
        | "stop-process"
        | "shutdown"
        | "reboot"
        | "halt"
        | "poweroff"
        | "restart-computer"
        | "stop-computer"
        | "chmod"
        | "chown"
        | "chgrp"
        | "chattr"
        | "icacls"
        | "takeown"
        | "reg"
        | "bcdedit"
        | "systemctl"
        | "launchctl"
        | "sc"
        | "defaults"
        | "setx"
        | "crontab"
        | "set-executionpolicy" => {
            add(Risk::ChangesSystem);
        }
        "curl" | "wget" | "ssh" | "scp" | "sftp" | "rsync" | "ftp" | "nc" | "ncat" | "telnet"
        | "invoke-webrequest" | "iwr" | "invoke-restmethod" | "irm" => {
            add(Risk::UsesNetwork);
            if any_arg(
                command,
                &["-o", "-O", "--output", "--remote-name", "-OutFile"],
            ) {
                add(Risk::ChangesFiles);
            }
        }
        "mv" | "cp" | "mkdir" | "touch" | "tee" | "ln" | "install" | "move-item" | "copy-item"
        | "new-item" | "set-content" | "add-content" | "out-file" | "move" | "copy" | "md"
        | "mkdirs" | "patch" | "unzip" | "zip" | "tar" | "7z" => add(Risk::ChangesFiles),
        "sed" | "gsed" if has_short_flag(command, 'i') || command.has_arg("--in-place") => {
            add(Risk::ChangesFiles);
        }
        "find" => {
            if command.has_arg("-delete") {
                add(Risk::DeletesFiles);
            }
            if any_arg(command, &["-fprint", "-fprint0", "-fprintf", "-fls"]) {
                add(Risk::ChangesFiles);
            }
            if any_arg(command, &["-exec", "-execdir", "-ok", "-okdir"]) {
                add(Risk::RunsOtherCode);
            }
        }
        "git" => git_risks(command, &mut add),
        "apt" | "apt-get" | "dnf" | "yum" | "pacman" | "zypper" | "snap" | "flatpak" | "brew"
        | "port" | "winget" | "choco" | "scoop" | "pip" | "pip3" | "pipx" | "gem" | "npm"
        | "pnpm" | "yarn" | "cargo" | "go" | "uv" | "poetry" | "conda" | "dotnet" => {
            package_risks(name, command, &mut add);
        }
        _ => {}
    }
    let inline_code = INTERPRETERS.contains(&name)
        && interpreter_rule(command).is_none()
        && !is_version_query(command);
    if LAUNCHERS.contains(&name) || is_wrapper(name) && !is_command_lookup(command) || inline_code {
        add(Risk::RunsOtherCode);
    }
    // Inline code is in a language Sovra does not read, so nothing about it is known.
    if inline_code {
        add(Risk::HardToCheck);
    }
}

fn git_risks(command: &SimpleCommand, add: &mut impl FnMut(Risk)) {
    // `-c name=value` can name a program for git to run (an alias, a pager, an
    // ssh command), and `--exec-path` swaps git's own programs.
    // Only before the subcommand: `git switch -c name` just makes a branch.
    let args = command.args();
    let global = git_parts(command).map_or(args, |(_, rest)| &args[..args.len() - rest.len() - 1]);
    if global.iter().any(|word| {
        ["-c", "--config-env", "--exec-path"]
            .iter()
            .any(|option| word.text == *option || word.text.starts_with(&format!("{option}=")))
    }) {
        add(Risk::HardToCheck);
    }
    match git_parts(command).map(|(sub, _)| sub) {
        Some("push" | "pull" | "fetch" | "clone" | "ls-remote") => add(Risk::UsesNetwork),
        Some("reset" | "clean" | "rm") if !command.has_arg("--soft") => add(Risk::DeletesFiles),
        Some(
            "commit" | "add" | "checkout" | "switch" | "merge" | "rebase" | "stash" | "restore"
            | "apply" | "cherry-pick" | "revert" | "tag" | "mv" | "init",
        ) => add(Risk::ChangesFiles),
        _ => {}
    }
    if git_is_destructive(command) {
        add(Risk::DeletesFiles);
    }
}

fn package_risks(name: &str, command: &SimpleCommand, add: &mut impl FnMut(Risk)) {
    let installs = matches!(
        subcommand(command),
        Some(
            "install"
                | "i"
                | "add"
                | "remove"
                | "rm"
                | "uninstall"
                | "upgrade"
                | "update"
                | "purge"
                | "autoremove"
                | "ci"
                | "sync"
                | "get"
                | "-S"
                | "-R"
                | "-Syu"
        )
    ) || (name == "pacman"
        && command
            .args()
            .first()
            .is_some_and(|w| w.text.starts_with("-S") || w.text.starts_with("-R")));
    if installs {
        add(Risk::InstallsSoftware);
        add(Risk::UsesNetwork);
    }
}

/// Programs that get a web page, whichever one they are asked for.
const WEB_READERS: &[&str] = &[
    "curl",
    "wget",
    "iwr",
    "invoke-webrequest",
    "irm",
    "invoke-restmethod",
    "aria2c",
    "axel",
    "lynx",
    "w3m",
    "links",
    "elinks",
    "http",
    "https",
    "xh",
    "yt-dlp",
    "youtube-dl",
    "nc",
    "ncat",
    "socat",
    "telnet",
    "ftp",
    "lftp",
];

/// Whether the command can read a web page of its own choosing: it is a program for that,
/// it is given a web address, or it starts one of them somewhere else (`docker exec web curl …`).
/// What a script or another program does by itself cannot be told from its words.
pub(crate) fn reads_the_web(command: &SimpleCommand) -> bool {
    WEB_READERS.contains(&command.program_name().as_str())
        || command.args().iter().any(|word| {
            let text = word.text.to_ascii_lowercase();
            ["http://", "https://", "ftp://", "www."]
                .iter()
                .any(|address| text.contains(address))
                || text
                    .split(|c: char| !c.is_ascii_alphanumeric())
                    .any(|part| matches!(part, "curl" | "wget"))
        })
}

/// `curl … | sh`: something downloaded flows straight into a shell or interpreter.
pub(crate) fn pipes_download_into_code(commands: &[SimpleCommand]) -> bool {
    commands.windows(2).any(|pair| {
        let from = pair[0].program_name();
        let to = pair[1].program_name();
        pair[0].joiner == Joiner::Pipe
            && matches!(
                from.as_str(),
                "curl" | "wget" | "iwr" | "invoke-webrequest" | "irm" | "invoke-restmethod"
            )
            && (LAUNCHERS.contains(&to.as_str()) || INTERPRETERS.contains(&to.as_str()))
    })
}
