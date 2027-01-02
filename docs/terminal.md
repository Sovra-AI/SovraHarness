# Terminal access

How Sovra runs commands on this computer, with Allow once / Always allow on a
chat card.

Sovra can run commands on the person's computer through one chat tool,
`run_terminal_command`. Commands outside the read-only set and saved allow rules
wait for an approval card in chat. Risky or opaque forms always ask, even when a
saved rule would otherwise match. Approved commands run with your OS permissions.
There is no operating-system sandbox. Project commands in the
[Code tab](code-tab.md) use that tab's own approval rules, not these.

## How a command is decided

```
model call ──► sovra-adk TerminalTool ──► TerminalAccess (port, sovra-core)
                                              │
                         sovra-runtime TerminalRuntime::run
                                              │
            TerminalPolicy::evaluate (pure, sovra-core/src/terminal)
               │                         │
         Verdict::Run               Verdict::Ask ──► Event::Terminal(Call AwaitingApproval)
               │                         │            ◄── Command::Terminal(Decide)
               ▼                         ▼
        process::run (tokio, own process group, stdin closed)
               │  Event::Terminal(Output) every 80 ms
               ▼
        TerminalOutcome::report_for_model ──► tool result
```

The assistant must call this tool and do the work on the computer. It must not
paste a command in chat for you to copy or run, and it must not ask in chat
whether it may run a command or change files. The card is how you approve
(**Allow once** / **Always allow** / **Don't allow**); **Always allow** remembers
the suggested rule (the program plus its first plain word, or the program alone
when that word is a file path).

1. `parse::analyse` splits the command line into simple commands at `&&`, `||`,
   `;`, `|`, `|&`, `&` and newlines, removing quotes. On Windows the line is read
   as PowerShell: a backslash is ordinary, a backtick escapes, doubled quotes
   escape a quote, and `{ … }` is a script block. It strips pass-through
   wrappers (`timeout 30`, `nice`, `time`, `nohup`, `stdbuf`, `command`,
   `builtin`, `noglob`) and leading `NAME=value` assignments, so
   `NO_COLOR=1 timeout 30 npm test` is checked as `npm test`.
2. Anything it cannot read with certainty makes the whole command **opaque**:
   `$(…)`, backticks, `( … )`/`{ … }` groups, process substitution, here-docs,
   a variable or wildcard as the program, unbalanced quotes, a dangling `&&`,
   or more than 10,000 bytes. Opaque commands always ask and are never
   remembered.
3. Every simple command must be **read-only** (`ls`, `cat`, `grep`, `git status`,
   `git log`, …, with no redirect writing a file and no leading `NAME=value`) or
   match one of the person's **"always allow" rules**. Otherwise the person is
   asked. A saved rule still matches past a formatting assignment (`NO_COLOR`,
   `TERM`, `CI`, and similar). Any other assignment (`PATH=`, `LD_PRELOAD=`)
   never matches and is not remembered.
4. Some commands always ask and are never remembered, whatever the rules say:
   - **Launchers**: shells and `eval`, `sudo`, `env`, `xargs`, `ssh`, `awk`, `watch`,
     environment runners, and interpreters running inline code such as `python -c`.
   - **Destructive programs**: `rm`, `dd`, `chmod`, `kill`, `shutdown`, `reg` and
     similar.
   - **Code-running forms of otherwise safe tools**: `find -exec`, `-execdir`,
     `-ok` or `-delete` (and find flags that write a file), options before a git
     subcommand (`git -c`, `git -C`), git commands that throw work away
     (`git push --force`, `git reset --hard`, and similar), `rg --pre`, `sed`
     (whose script can run programs), and flags that hand a program to another
     tool (`sort --compress-program`, `tar --to-command`, `curl --config`).
   - **Background jobs** (`&`), which would outlive the time limit and the Stop button.
   - A download piped into a shell or interpreter (`curl … | sh`).
5. The card offers **Allow once**, **Always allow “npm test”** when one safe rule
   fits (**Always allow these** when there are several) and **Don't allow**. The
   rule is the program plus its first plain word (`npm test`, `cargo build`,
   `git log`), or the program alone when that word is a file path
   (`cat notes.txt`). For a script run by an interpreter it is the script
   (`python3 manage.py`) or module (`python -m pytest`). A compound command
   offers one rule per unapproved part only when every part can be remembered
   and there are five or fewer. More than five, a background job, or any part
   that must always ask, and there is no **Always allow**.
6. A [scheduled task](schedules.md#when-web-search-is-off) that runs while **Web
   search** is off is asked about every command that reads a web page: `curl`, `wget`
   and similar programs, and any command with a web address in it. A saved rule does
   not cover it then, and the card has no **Always allow**. What a script or another
   program you always allowed does by itself is not checked.

The card has the colour of its state at its edge and says **Wants to run** over the
whole command, which is never cut while you are asked. **Always allow** shows the rule
it saves inside the button, and **Don't allow** stands apart at the end of the row.
While the command runs the card says **Running** and has **Stop**. Once it is over it
folds to one line in the conversation, for example "Ran npm test · Done in 4.2s". Press
the line to see the command, its output and the copy buttons again. A command that
failed stays open, with a mark before it, until you fold it. Why a command ran without
asking stays under the line either way.

A paired phone shows that same card on the chat, including when this window is on
another page or the card has scrolled out of view. It offers the same choices:
**Allow once** runs the command once, **Always allow** saves the same rule, and
**Don't allow** declines it. A choice the card does not show does nothing. After
the card is answered, or the wait ends, the phone no longer offers it.

Text allow rules are a convenience, not a sandbox. An approved command runs with
your OS permissions. Review the full command, working directory, and side effects
before approving it. Use Settings to remove a saved rule when it is no longer needed.

When this conversation is open as the card first appears, the card is placed
right after the message that led to it, before Sovra's reply about it, and stays
there (`CallView::after_message`, set once). If another conversation was open,
the card is shown at the end of its own conversation. The chat keeps up to 200
cards and forgets the oldest finished command first.

## Running a command

- **Shell.** On Windows: `pwsh`, else Windows PowerShell, with `-NoLogo
  -NoProfile -NonInteractive`, UTF-8 output and progress bars off. Elsewhere:
  the person's login shell if it is bash or zsh, else bash, else `/bin/sh`,
  with `-c`.
- **Environment.** Apps started from a desktop launcher miss `PATH` entries
  added in shell profiles (Homebrew, nvm, cargo). On macOS and Linux, Sovra
  reads the chosen shell's environment once, with a 10 s limit, and ignores
  anything printed before a marker. Bash uses `-l -i` in its own session, so
  job control does not stop the probe; zsh uses `-l -i +m`; `sh` is a login
  shell but not interactive. Windows is not probed. `NO_COLOR`, `TERM=dumb`,
  `PAGER=cat`, `GIT_TERMINAL_PROMPT=0` and similar keep output plain and stop
  tools from waiting for input.
- **Folder.** Commands start in your home folder. Another folder must already
  exist and be a full path, or `~`.
- **Isolation from hangs.** stdin is closed, so a program asking a question
  fails at once instead of hanging. Each command runs in its own process group
  (Unix) or new process group without a console window (Windows). When a PTY is
  used for output it is not a controlling terminal, so a program that waits for
  a keyboard still sees EOF on stdin.
- **Stopping.** A timeout (default 120 s, at most 600 s), the card's **Stop**
  button, or switching terminal access off sends SIGTERM to the whole group,
  then SIGKILL after two seconds (`taskkill /T /F` on Windows). Stopping the
  chat, or the connection going quiet after the command has started, drops the
  tool and ends a **running** group at once. A card that is still waiting stays
  decidable: that drop does not expire it, time spent waiting does not count as
  the connection going quiet, and **Allow once** / **Always allow** still start
  the process. The approval wait itself is ten minutes. If the shell exits while
  a background child still holds its output, Sovra waits 300 ms and then ends the
  group.
- **Output.** On Unix, stdout and stderr share a PTY when one can be opened, so
  programs that line-buffer on a tty flush as they print. That PTY is not a
  controlling terminal, and stdin stays closed. If a PTY cannot be opened, and
  on Windows, the streams are pipes; the card can still read output while the
  command runs. Bytes are decoded incrementally: lossy UTF-8 across reads, ANSI
  escape codes removed, carriage-return progress bars collapsed to their final
  state, and lines capped at 4 KiB. The chat receives batches every 80 ms (at
  most 500 lines per batch, extra lines counted) and keeps the last 500 lines per
  card. The model receives the first 12 KiB and last 18 KiB with a note of what
  was left out.
- **Time limits.** ADK cancels tools after five minutes. When the terminal tool is
  offered, the orchestrator's tool timeout is raised to cover the ten-minute
  approval wait plus the longest command.

## The host description

At start-up the runtime detects the operating system and version
(`/etc/os-release`, else `uname` on Linux; `sw_vers` on macOS; `ver` on Windows;
`uname` on another Unix), architecture, shell and starting folder.
These go into the tool description, so the model writes PowerShell on Windows,
BSD flags on macOS and so on. A probe that fails or takes more than two seconds
is skipped, and the description then uses the family name.

## Settings and storage

`TerminalPolicy { enabled, rules }` is saved as versioned JSON at
`<app data>/terminal/settings.json` with write-then-rename. Access starts on,
with no saved rules. Settings → Advanced → Terminal
(**Let Sovra use the terminal**) switches access on or off and lists the
always-allowed rules, each with **Remove**. Switching off declines waiting
cards, stops running commands and removes the tool from the next turn. If the
saved file cannot be read, or was written by a newer Sovra, it is kept beside
the new file (the name ends in “unreadable”) and Sovra starts again with access
on and no saved rules, and says so in Settings. The terminal is restricted to
sessions with private access. That includes the desktop and authenticated
messaging-owner sessions; other senders do not receive private tools. See
[Messaging](communications.md).

## Where the code is

| Concern | File |
| ------- | ---- |
| Parsing, classification, policy, protocol, state, labels | `crates/sovra-core/src/terminal/` |
| Tool definition and timeout | `crates/sovra-adk/src/terminal.rs` |
| Approval wait, persistence, processes, host detection | `crates/sovra-runtime/src/terminal*` |
| Chat card and Settings section | `crates/sovra-ui/src/terminal_card.rs`, `terminal_settings.rs` |
| Composition (paths, `$SHELL`, `PATH`) | `crates/sovra-app/src/main.rs` |
