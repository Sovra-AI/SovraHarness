//! The Code page's terminal: the person's own shell in the project folder, run in a
//! pseudo-terminal (`ConPTY` on Windows) as `OpenCode`'s terminal pane. Blocking
//! tasks read and write independently. An owned task feeds output to the screen and
//! sends the page a picture of the screen at most once a frame, when it looks different.

mod reflow;

use std::io::{Read as _, Write as _};
use std::num::NonZeroU16;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[cfg(unix)]
use nix::{
    sys::signal::{Signal, killpg},
    unistd::{Pid, getsid},
};
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use sovra_core::Event;
use sovra_core::code::CodeEvent;
use sovra_core::code::console::{
    ConsoleColor, ConsoleScreen, ConsoleStyle, HISTORY_LINES, MAX_INPUT_BYTES, clamp_size,
    push_run, scroll_to, trim_runs,
};

use super::Events;
use super::live_output::Listener;
use super::turn::lock;

/// Most characters of a window title kept: a program may send any length.
const MAX_TITLE_CHARS: usize = 120;

/// Keep the host's shell name and exit status with the screen. Programs may
/// change the title (`ESC ] 0 ; title BEL`), but cannot change those two.
#[derive(Debug, Default)]
struct ScreenInfo {
    shell: String,
    title: String,
    ended: Option<String>,
    /// Whether it ended without an error, once it has ended.
    ended_ok: Option<bool>,
    /// Bells the program has rung: how a coding program says it wants the person.
    bells: u32,
}

/// What a terminal knows about the program in it, for
/// [`sovra_core::code::terminal_state::fold`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Heard {
    pub(super) title: String,
    pub(super) bells: u32,
    /// What the screen shows, as one number: the same screen gives the same number.
    /// `None` while the program has drawn nothing.
    pub(super) shows: Option<u64>,
    pub(super) ended: Option<bool>,
    pub(super) bracketed_paste: bool,
}

pub(super) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

impl vt100::Callbacks for ScreenInfo {
    fn audible_bell(&mut self, _: &mut vt100::Screen) {
        self.bells = self.bells.saturating_add(1);
    }

    fn set_window_title(&mut self, _: &mut vt100::Screen, title: &[u8]) {
        self.title = String::from_utf8_lossy(title)
            .chars()
            .filter(|c| !c.is_control())
            .take(MAX_TITLE_CHARS)
            .collect();
    }
}

type Parser = vt100::Parser<ScreenInfo>;
/// How often the page hears about a busy screen.
const FRAME: Duration = Duration::from_millis(40);
/// Allow the shell to save its history on hangup, as portable-pty does.
#[cfg(unix)]
const HANGUP_GRACE: Duration = Duration::from_millis(200);

/// A busy shell cannot stall the Code dispatcher or other terminals. Even
/// full-size pastes waiting for the writer use at most 4 MiB per terminal.
const INPUT_SLOTS: usize = 64;

fn queue_input(input: &async_channel::Sender<Vec<u8>>, data: &str) -> Result<(), String> {
    if data.len() > MAX_INPUT_BYTES {
        return Err("That is too much to type into the terminal at once.".to_owned());
    }
    input
        .try_send(data.as_bytes().to_vec())
        .map_err(|err| match err {
            async_channel::TrySendError::Full(_) => {
                "The terminal is busy. Check the last line and try again.".to_owned()
            }
            async_channel::TrySendError::Closed(_) => {
                "The terminal has ended. Start it again.".to_owned()
            }
        })
}

/// One open terminal. Closing (or dropping) it ends the shell and its tasks.
pub(super) struct Console {
    master: Mutex<Box<dyn MasterPty + Send>>,
    input: async_channel::Sender<Vec<u8>>,
    /// The writer stays owned even after its queue closes. The Unix PTY
    /// writes a newline on drop, so it must outlive the child process.
    _writer: tokio::task::JoinHandle<Box<dyn std::io::Write + Send>>,
    child: Arc<Mutex<Box<dyn Child + Send + Sync>>>,
    parser: Arc<Mutex<Parser>>,
    /// Set when the terminal is closed, so the task that shows the screen says no
    /// more about it: a screen sent after "closed" would bring it back on the page.
    closed: Arc<std::sync::atomic::AtomicBool>,
    /// Set when the page may show something else than the task sent last: it was sent
    /// another place in the output, or typing came back from one.
    show_again: Arc<std::sync::atomic::AtomicBool>,
    reading: tokio::task::JoinHandle<()>,
    showing: tokio::task::JoinHandle<()>,
    #[cfg(unix)]
    stopping: Option<TerminalJobs>,
}

impl std::fmt::Debug for Console {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Console").finish_non_exhaustive()
    }
}

/// A shell with job control can put the foreground program in a separate
/// process group. Both groups must release the slave before dropping the
/// writer, whose Unix destructor sends a newline.
#[cfg(unix)]
struct TerminalJobs {
    shell: Pid,
    foreground: Option<Pid>,
}

#[cfg(unix)]
impl TerminalJobs {
    fn active(child: &mut dyn Child, master: &dyn MasterPty) -> Option<Self> {
        if child.try_wait().ok()?.is_some() {
            return None;
        }
        // portable-pty starts a new session with this child as leader.
        // Never target a process group shared with the application.
        let shell = Pid::from_raw(i32::try_from(child.process_id()?).ok()?);
        if shell.as_raw() <= 1 || getsid(Some(shell)) != Ok(shell) {
            return None;
        }
        let foreground = master
            .process_group_leader()
            .map(Pid::from_raw)
            .filter(|group| *group != shell && group.as_raw() > 1);
        Some(Self { shell, foreground })
    }

    fn signal(&self, signal: Signal) {
        if let Some(group) = self.foreground
            && getsid(Some(group)) == Ok(self.shell)
        {
            let _ = killpg(group, signal);
        }
        let _ = killpg(self.shell, signal);
    }
}

fn size(value: u16) -> NonZeroU16 {
    NonZeroU16::new(value).unwrap_or(NonZeroU16::MIN)
}

fn color(color: vt100::Color) -> ConsoleColor {
    match color {
        vt100::Color::Default => ConsoleColor::Default,
        vt100::Color::Idx(index) => ConsoleColor::Indexed(index),
        vt100::Color::Rgb(red, green, blue) => ConsoleColor::Rgb(red, green, blue),
    }
}

fn style(cell: &vt100::Cell) -> ConsoleStyle {
    ConsoleStyle {
        fg: color(cell.fgcolor()),
        bg: color(cell.bgcolor()),
        bold: cell.bold(),
        dim: cell.dim(),
        italic: cell.italic(),
        underline: cell.underline(),
        inverse: cell.inverse(),
    }
}

/// One row's text without trailing spaces, and its colours in step with that text.
fn row(
    screen: &vt100::Screen,
    row: u16,
    cols: u16,
) -> (String, Vec<sovra_core::code::console::ConsoleRun>) {
    let mut text = String::new();
    let mut runs = Vec::new();
    for col in 0..cols {
        let Some(cell) = screen.cell(row, col) else {
            break;
        };
        // The second half of a wide character holds nothing of its own.
        if cell.is_wide_continuation() {
            continue;
        }
        let contents = if cell.has_contents() {
            cell.contents()
        } else {
            " "
        };
        text.push_str(contents);
        let chars = u16::try_from(contents.chars().count()).unwrap_or(u16::MAX);
        push_run(&mut runs, chars, style(cell));
    }
    let kept = text.trim_end().chars().count();
    text.truncate(text.trim_end().len());
    // Colour past the last character still shows when it has a background.
    let mut seen = 0usize;
    let mut cut = Vec::new();
    for run in runs {
        let plain_tail = seen >= kept
            && run.style.bg == ConsoleColor::Default
            && !run.style.inverse
            && !run.style.underline;
        if plain_tail {
            break;
        }
        seen += usize::from(run.chars);
        cut.push(run);
    }
    (text, trim_runs(cut))
}

/// What the screen shows now.
fn picture(parser: &Mutex<Parser>) -> ConsoleScreen {
    let parser = lock(parser);
    let screen = parser.screen();
    let info = parser.callbacks();
    let (height, cols) = screen.size();
    let (rows, styles): (Vec<_>, Vec<_>) = (0..height.get())
        .map(|index| row(screen, index, cols.get()))
        .unzip();
    let scrolled = u32::try_from(screen.scrollback()).unwrap_or(u32::MAX);
    ConsoleScreen {
        rows,
        // Most screens are plain: send no colours at all then.
        styles: if styles.iter().all(Vec::is_empty) {
            Vec::new()
        } else {
            styles
        },
        history: u32::try_from(screen.scrollback_len()).unwrap_or(u32::MAX),
        scrolled,
        // The cursor belongs to the newest output, not to what is scrolled back to.
        cursor: (!screen.hide_cursor() && scrolled == 0 && info.ended.is_none())
            .then(|| screen.cursor_position()),
        cols: cols.get(),
        shell: info.shell.clone(),
        title: info.title.clone(),
        application_cursor: screen.application_cursor(),
        bracketed_paste: screen.bracketed_paste(),
        ended: info.ended.clone(),
    }
}

/// Moves the view `lines` up (or down when negative), within what is kept.
fn scroll(parser: &Mutex<Parser>, lines: i32) {
    let mut parser = lock(parser);
    let screen = parser.screen_mut();
    let history = u32::try_from(screen.scrollback_len()).unwrap_or(u32::MAX);
    let scrolled = u32::try_from(screen.scrollback()).unwrap_or(u32::MAX);
    let to = scroll_to(scrolled, lines, history);
    screen.set_scrollback(usize::try_from(to).unwrap_or(usize::MAX));
}

/// One program to run in a terminal instead of the person's shell: a helper's own
/// sign-in, which asks its questions and ends, or what Run starts for a web project.
pub(super) struct Program {
    pub(super) command: std::ffi::OsString,
    pub(super) args: Vec<std::ffi::OsString>,
    /// The person's login-shell settings, so the program finds what it would find
    /// in their own terminal.
    pub(super) variables: Vec<(std::ffi::OsString, std::ffi::OsString)>,
    /// What stands above its output, as the person would have typed it.
    pub(super) heading: Option<String>,
    /// Called once when the program ends by itself, with whether it said it worked.
    /// Not called when the terminal is closed first.
    pub(super) after: Box<dyn FnOnce(bool) + Send>,
}

impl Console {
    /// Starts the person's shell in `folder` and begins sending its screen.
    /// `listener` reads everything it prints.
    #[expect(
        clippy::too_many_arguments,
        reason = "each is a distinct part of one terminal: its place, its size and who hears from it"
    )]
    pub(super) async fn open(
        folder: PathBuf,
        cols: u16,
        rows: u16,
        session_id: String,
        console: u32,
        listener: Option<Listener>,
        events: Events,
        spawner: &tokio::runtime::Handle,
    ) -> Result<Self, String> {
        // Checking the folder, looking up a login shell and spawning a PTY
        // can all block, particularly on network-mounted projects.
        let runtime = spawner.clone();
        spawner
            .spawn_blocking(move || {
                Self::start(
                    &folder, cols, rows, session_id, console, listener, events, &runtime, None,
                )
            })
            .await
            .map_err(|_| "The terminal could not start. Try again.".to_owned())?
    }

    /// Runs `program` in `folder` instead of a shell; otherwise as [`Self::open`].
    #[expect(
        clippy::too_many_arguments,
        reason = "each is a distinct part of one terminal: its place, its size and who hears from it"
    )]
    pub(super) fn run(
        program: Program,
        folder: &Path,
        cols: u16,
        rows: u16,
        session_id: String,
        console: u32,
        listener: Option<Listener>,
        events: Events,
        spawner: &tokio::runtime::Handle,
    ) -> Result<Self, String> {
        Self::start(
            folder,
            cols,
            rows,
            session_id,
            console,
            listener,
            events,
            spawner,
            Some(program),
        )
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one place starts both kinds of terminal; each argument is a distinct thing it needs"
    )]
    fn start(
        folder: &Path,
        cols: u16,
        rows: u16,
        session_id: String,
        console: u32,
        listener: Option<Listener>,
        events: Events,
        spawner: &tokio::runtime::Handle,
        program: Option<Program>,
    ) -> Result<Self, String> {
        let (cols, rows) = clamp_size(cols, rows);
        let failed =
            |error: &dyn std::fmt::Display| format!("The terminal could not start: {error}.");
        let pair = native_pty_system()
            .openpty(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|error| failed(&error))?;
        // If a pipe cannot be allocated there must be no child left behind.
        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|error| failed(&error))?;
        let mut writer = pair.master.take_writer().map_err(|error| failed(&error))?;
        let mut info = ScreenInfo::default();
        let mut heading = None;
        let (mut command, after) = if let Some(program) = program {
            heading = program.heading;
            let mut command = CommandBuilder::new(&program.command);
            command.args(program.args);
            for (key, value) in &program.variables {
                command.env(key, value);
            }
            (command, Some(program.after))
        } else {
            let command = shell();
            // Report the PTY's login shell (ComSpec on Windows), which
            // can differ from the shell used for model commands.
            info.shell = Path::new(&command.get_shell())
                .file_name()
                .and_then(std::ffi::OsStr::to_str)
                .unwrap_or_default()
                .chars()
                .filter(|c| !c.is_control())
                .take(MAX_TITLE_CHARS)
                .collect();
            // On Unix portable-pty silently falls back to the person's
            // home directory if the chosen project folder is missing.
            if !folder.is_dir() {
                return Err(
                    "The project folder is unavailable. Choose a folder and try again.".to_owned(),
                );
            }
            (command, None)
        };
        command.cwd(folder);
        command.env("TERM", "xterm-256color");
        // The person's own terminal is not an agent's: what it runs is never taken
        // for a leftover of one, even when Sovra was started from an agent's command.
        command.env_remove(sovra_core::code::unfinished::RUN_MARK);
        let child = pair
            .slave
            .spawn_command(command)
            .map_err(|error| failed(&error))?;
        // The shell holds its own end; ours would keep the terminal open after it ends.
        drop(pair.slave);
        let parser = Arc::new(Mutex::new(vt100::Parser::new_with_callbacks(
            size(rows),
            size(cols),
            HISTORY_LINES,
            info,
        )));
        if let Some(heading) = heading {
            let plain: String = heading.chars().filter(|c| !c.is_control()).collect();
            lock(&parser).process(format!("$ {plain}\r\n").as_bytes());
        }
        let child = Arc::new(Mutex::new(child));
        let (input, keys) = async_channel::bounded::<Vec<u8>>(INPUT_SLOTS);
        let writing = spawner.spawn_blocking(move || {
            while let Ok(data) = keys.recv_blocking() {
                if keys.is_closed()
                    || writer
                        .write_all(&data)
                        .and_then(|()| writer.flush())
                        .is_err()
                {
                    break;
                }
            }
            writer
        });
        let (bytes, printed) = async_channel::bounded::<Vec<u8>>(256);
        let reading = spawner.spawn_blocking(move || {
            let mut buffer = [0u8; 8192];
            loop {
                match reader.read(&mut buffer) {
                    Ok(0) | Err(_) => break,
                    Ok(read) => {
                        if bytes.send_blocking(buffer[..read].to_vec()).is_err() {
                            break;
                        }
                    }
                }
            }
        });
        let closed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let show_again = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let showing = spawner.spawn({
            let (parser, child) = (Arc::clone(&parser), Arc::clone(&child));
            let closed = Arc::clone(&closed);
            let show_again = Arc::clone(&show_again);
            let input = input.clone();
            async move {
                let send = |screen: ConsoleScreen| {
                    events.send(Event::Code(CodeEvent::Console {
                        session_id: session_id.clone(),
                        console,
                        screen: Some(screen),
                    }))
                };
                let show = |bytes: &[u8]| {
                    lock(&parser).process(bytes);
                    if let Some(listener) = &listener {
                        listener.hear(bytes);
                    }
                };
                let mut sent = None;
                while let Ok(first) = printed.recv().await {
                    show(&first);
                    // Whatever else arrives within a frame goes into the same picture.
                    let frame = tokio::time::sleep(FRAME);
                    tokio::pin!(frame);
                    loop {
                        tokio::select! {
                            () = &mut frame => break,
                            more = printed.recv() => match more {
                                Ok(more) => show(&more),
                                Err(_) => break,
                            },
                        }
                    }
                    let again = show_again.swap(false, std::sync::atomic::Ordering::SeqCst);
                    let now = picture(&parser);
                    if again || sent.as_ref() != Some(&now) {
                        let _ = send(now.clone()).await;
                        sent = Some(now);
                    }
                }
                input.close();
                // The PTY can close before the shell or login process exits. Wait for its
                // actual result without holding the lock needed by Close.
                let status = loop {
                    if closed.load(std::sync::atomic::Ordering::SeqCst) {
                        return;
                    }
                    let result = lock(&child).try_wait();
                    match result {
                        Ok(None) => tokio::time::sleep(FRAME).await,
                        Ok(status) => break status,
                        Err(_) => break None,
                    }
                };
                let worked = status
                    .as_ref()
                    .is_some_and(portable_pty::ExitStatus::success);
                lock(&parser).callbacks_mut().ended_ok = Some(worked);
                lock(&parser).callbacks_mut().ended = Some(match (&status, &after) {
                    (Some(status), None) if !worked => {
                        format!("The shell ended with code {}.", status.exit_code())
                    }
                    (Some(_), None) => "The shell ended.".to_owned(),
                    (None, None) => "Couldn’t confirm the shell’s exit status.".to_owned(),
                    (Some(status), Some(_)) if !worked => {
                        format!("It ended with code {}.", status.exit_code())
                    }
                    (Some(_), Some(_)) => "It has finished.".to_owned(),
                    (None, Some(_)) => "Couldn’t confirm how it ended.".to_owned(),
                });
                let _ = send(picture(&parser)).await;
                if let Some(after) = after {
                    after(worked);
                }
            }
        });
        Ok(Self {
            master: Mutex::new(pair.master),
            input,
            _writer: writing,
            child,
            parser,
            closed,
            show_again,
            reading,
            showing,
            #[cfg(unix)]
            stopping: None,
        })
    }

    pub(super) fn screen(&self) -> ConsoleScreen {
        self.show_again();
        picture(&self.parser)
    }

    /// What the program has said about itself so far.
    pub(super) fn heard(&self) -> Heard {
        let parser = lock(&self.parser);
        let info = parser.callbacks();
        let words = parser.screen().contents();
        let shows = (!words.trim().is_empty()).then(|| {
            use std::hash::{Hash as _, Hasher as _};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            words.hash(&mut hasher);
            hasher.finish()
        });
        Heard {
            title: info.title.clone(),
            bells: info.bells,
            shows,
            ended: info.ended_ok,
            bracketed_paste: parser.screen().bracketed_paste(),
        }
    }

    fn show_again(&self) {
        self.show_again
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// Types `data` into the shell.
    pub(super) fn input(&self, data: &str) -> Result<(), String> {
        queue_input(&self.input, data)?;
        // Typing is about the newest output: come back to it, as terminals do.
        lock(&self.parser).screen_mut().set_scrollback(0);
        self.show_again();
        Ok(())
    }

    /// Types `data` after `wait`. A message and the Enter that sends it must not
    /// arrive together: a program that reads them in one go takes the Enter for a
    /// line of the message.
    pub(super) fn input_after(
        &self,
        data: &'static str,
        wait: Duration,
        spawner: &tokio::runtime::Handle,
    ) {
        let input = self.input.clone();
        spawner.spawn(async move {
            tokio::time::sleep(wait).await;
            // A terminal that closed meanwhile has nothing to type into.
            let _ = queue_input(&input, data);
        });
    }

    /// Moves the view `lines` up (or down when negative) through earlier output.
    pub(super) fn scroll(&self, lines: i32) -> ConsoleScreen {
        scroll(&self.parser, lines);
        self.screen()
    }

    pub(super) fn resize(&self, cols: u16, rows: u16) -> Result<(), String> {
        let (cols, rows) = clamp_size(cols, rows);
        // The shell can redraw as soon as the PTY notifies it. Hold output
        // until the grid is the size the shell is now drawing for.
        let mut parser = lock(&self.parser);
        lock(&self.master)
            .resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|error| format!("The terminal could not be resized: {error}."))?;
        reflow::resize(&mut parser, rows, cols);
        Ok(())
    }

    fn quiet(&self) {
        // Quiet first: ending the shell closes its output, which the task that
        // shows the screen would otherwise report as the shell ending by itself.
        self.closed.store(true, std::sync::atomic::Ordering::SeqCst);
        self.input.close();
        self.showing.abort();
        self.reading.abort();
    }

    /// Finish any frame already being sent before the actor reports a closed
    /// tab. Killing and reaping the child can block through its hangup handler.
    pub(super) async fn close(mut self) {
        self.quiet();
        let _ = (&mut self.showing).await;
        // With the status poller stopped, the shell's PID stays reserved
        // until Drop reaps it, even if it exits during the grace period.
        #[cfg(unix)]
        {
            self.stopping =
                TerminalJobs::active(lock(&self.child).as_mut(), lock(&self.master).as_ref());
            if let Some(jobs) = &self.stopping {
                jobs.signal(Signal::SIGHUP);
                tokio::time::sleep(HANGUP_GRACE).await;
            }
        }
        if let Err(error) = tokio::task::spawn_blocking(move || drop(self)).await {
            tracing::warn!(%error, "terminal cleanup stopped unexpectedly");
        }
    }
}

/// The person's own shell, as their terminal starts it.
#[cfg(not(all(test, unix)))]
fn shell() -> CommandBuilder {
    CommandBuilder::new_default_prog()
}

/// A plain shell for the tests. The person's own reads their start-up files first. That is
/// most of a terminal test's time, more than it waits for on a busy computer, and not what
/// it is about. This one says nothing before a command's output. The price: no test starts
/// the shell a person really gets, the one line above.
#[cfg(all(test, unix))]
fn shell() -> CommandBuilder {
    let mut shell = CommandBuilder::new("/bin/sh");
    shell.env_remove("ENV");
    shell.env("PS1", "");
    shell
}

impl Drop for Console {
    fn drop(&mut self) {
        // Also covers cancellation before normal close can run.
        self.quiet();
        // An ended terminal can stay visible for hours. Never signal its
        // old process ID once reaped, since the OS can reuse that ID.
        let mut child = lock(&self.child);
        #[cfg(unix)]
        if let Some(jobs) = self
            .stopping
            .take()
            .or_else(|| TerminalJobs::active(child.as_mut(), lock(&self.master).as_ref()))
        {
            jobs.signal(Signal::SIGKILL);
        }
        if matches!(child.try_wait(), Ok(None)) && child.kill().is_ok() {
            let _ = child.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use sovra_core::code::console::ConsoleRun;

    #[cfg(unix)]
    #[tokio::test]
    async fn closing_the_terminal_does_not_press_enter_on_an_unsubmitted_line() {
        check_unsent_line(true).await;
        check_unsent_line(false).await;
    }

    #[cfg(unix)]
    async fn check_unsent_line(orderly: bool) {
        let folder = tempfile::tempdir().unwrap();
        let (sender, shown) = async_channel::unbounded();
        // A job in the shell holds the PTY open even after its parent exits.
        // Both ignore hangups. An early writer drop would submit the line.
        let console = Console::run(
            Program {
                command: "sh".into(),
                args: vec![
                    "-c".into(),
                    "trap '' HUP; sh -c 'printf ready; read -r line && printf sent > submitted'; :"
                        .into(),
                ],
                variables: Vec::new(),
                heading: None,
                after: Box::new(|_| {}),
            },
            folder.path(),
            80,
            10,
            "test".into(),
            sovra_core::code::console::FIRST,
            None,
            Events::from(sender),
            &tokio::runtime::Handle::current(),
        )
        .unwrap();
        console.input("unsent").unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            while let Ok(Event::Code(CodeEvent::Console {
                screen: Some(screen),
                ..
            })) = shown.recv().await
            {
                let output = screen.rows.join(" ");
                if output.contains("ready") && output.contains("unsent") {
                    return;
                }
            }
            panic!("the program closed before receiving the line");
        })
        .await
        .unwrap();
        let child = Arc::clone(&console.child);
        let reader = console.reading.abort_handle();
        tokio::time::timeout(Duration::from_secs(5), async move {
            if orderly {
                console.close().await;
            } else {
                tokio::task::spawn_blocking(move || drop(console))
                    .await
                    .unwrap();
            }
        })
        .await
        .expect("close finishes even when the program ignores a hangup");
        assert!(lock(&child).try_wait().unwrap().is_some());
        tokio::time::timeout(Duration::from_secs(2), async {
            while !reader.is_finished() {
                tokio::time::sleep(FRAME).await;
            }
        })
        .await
        .expect("the reader was released along with the shell's job");
        assert!(!folder.path().join("submitted").exists());
    }

    /// A program may print what changes nothing on the screen, such as colours that
    /// nothing is written in.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_screen_that_looks_the_same_is_not_sent_again() {
        let folder = tempfile::tempdir().unwrap();
        let (sender, shown) = async_channel::unbounded();
        let console = Console::run(
            Program {
                command: "sh".into(),
                args: vec![
                    "-c".into(),
                    "stty -echo; printf ready; read -r line; for i in 1 2 3 4 5; do printf '\\033[0m'; sleep 0.1; done; printf done; read -r line; printf '\\033[0m'; read -r line"
                        .into(),
                ],
                variables: Vec::new(),
                heading: None,
                after: Box::new(|_| {}),
            },
            folder.path(),
            80,
            10,
            "test".into(),
            sovra_core::code::console::FIRST,
            None,
            Events::from(sender),
            &tokio::runtime::Handle::current(),
        )
        .unwrap();
        let until = async |words: &str| {
            let mut screens = Vec::new();
            tokio::time::timeout(Duration::from_secs(10), async {
                loop {
                    let Ok(Event::Code(CodeEvent::Console {
                        screen: Some(screen),
                        ..
                    })) = shown.recv().await
                    else {
                        panic!("the program goes on");
                    };
                    let there = screen.rows.join(" ").contains(words);
                    screens.push(screen);
                    if there {
                        return screens;
                    }
                }
            })
            .await
            .expect("it is shown")
        };
        until("ready").await;
        console.input("go\r").unwrap();
        let screens = until("done").await;
        let same = screens.windows(2).filter(|two| two[0] == two[1]).count();
        assert_eq!(same, 0, "{} screens", screens.len());

        // Typing comes back to the newest output, and the page may show an earlier
        // place that was sent to it since: it is told, looking the same or not.
        console.input("\r").unwrap();
        until("done").await;
        console.close().await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn one_program_runs_in_the_terminal_and_says_when_it_has_ended() {
        let folder = tempfile::tempdir().unwrap();
        let (sender, shown) = async_channel::unbounded();
        let (ended, end) = async_channel::bounded(1);
        let run = |script: &'static str, ended: async_channel::Sender<bool>| {
            // `sh` stands in for a tool's own login command: it prints, reads a
            // line from the keyboard and ends.
            Console::run(
                Program {
                    command: "sh".into(),
                    args: match script {
                        "ok" => &["-c", "printf 'Code: '; read code; echo signed-$code"],
                        // A login can close its terminal before reporting failure.
                        "late" => &["-c", "exec </dev/null >/dev/null 2>&1; sleep 0.2; exit 3"],
                        _ => &["-c", "exit 3"],
                    }
                    .iter()
                    .map(std::ffi::OsString::from)
                    .collect(),
                    variables: vec![("SOVRA_TEST_LOGIN".into(), "1".into())],
                    heading: None,
                    after: Box::new(move |worked| {
                        let _ = ended.try_send(worked);
                    }),
                },
                folder.path(),
                80,
                10,
                "sign-in:grok".into(),
                sovra_core::code::console::FIRST,
                None,
                Events::from(sender.clone()),
                &tokio::runtime::Handle::current(),
            )
            .expect("the program starts")
        };
        let console = run("ok", ended.clone());
        console.input("1234\r").unwrap();
        let worked = tokio::time::timeout(Duration::from_secs(10), end.recv())
            .await
            .expect("it ends")
            .unwrap();
        assert!(worked);
        let mut last = None;
        while let Ok(Event::Code(CodeEvent::Console {
            session_id,
            console,
            screen: Some(screen),
        })) = shown.try_recv()
        {
            assert_eq!((session_id.as_str(), console), ("sign-in:grok", 1));
            last = Some(screen);
        }
        let last = last.expect("its screens were sent");
        assert!(
            last.rows.iter().any(|row| row.contains("signed-1234")),
            "what was typed reached the program: {:?}",
            last.rows
        );
        assert_eq!(last.ended.as_deref(), Some("It has finished."));
        assert!(last.shell.is_empty(), "a sign-in is not the user's shell");
        assert_eq!(console.screen().ended, last.ended);
        assert_eq!(console.scroll(1).ended, last.ended);
        assert!(console.screen().cursor.is_none());
        drop(console);

        for script in ["late", "fail"] {
            let failed = run(script, ended.clone());
            let worked = tokio::time::timeout(Duration::from_secs(10), end.recv())
                .await
                .expect("it ends")
                .unwrap();
            assert!(!worked, "a failed login is not taken for a sign-in");
            drop(failed);
        }

        // Closed before it ends: nothing is reported as its own ending.
        let (quiet, heard) = async_channel::bounded(1);
        let closed = run("ok", quiet);
        drop(closed);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(heard.try_recv().is_err());
    }

    use super::*;

    #[test]
    fn a_busy_terminal_accepts_whole_inputs_in_order_and_bounds_the_backlog() {
        let (input, keys) = async_channel::bounded(2);
        queue_input(&input, "hello").unwrap();
        queue_input(&input, "\r").unwrap();
        assert!(queue_input(&input, "later\r").is_err());
        assert_eq!(keys.try_recv().unwrap(), b"hello");
        assert_eq!(keys.try_recv().unwrap(), b"\r");
        assert!(queue_input(&input, &"x".repeat(MAX_INPUT_BYTES + 1)).is_err());
        assert!(keys.is_empty());
        drop(keys);
        assert!(queue_input(&input, "closed").is_err());
    }

    fn terminal(rows: u16, cols: u16, printed: &str) -> Mutex<Parser> {
        let mut parser = vt100::Parser::new_with_callbacks(
            size(rows),
            size(cols),
            HISTORY_LINES,
            ScreenInfo::default(),
        );
        parser.process(printed.as_bytes());
        Mutex::new(parser)
    }

    #[test]
    fn narrowing_a_shell_wraps_completed_paths_without_losing_the_end_or_the_prompt() {
        let path = "/projects/orchard/test/weekly/notes.md";
        let term = terminal(
            5,
            44,
            &format!("\x1b[?2004h$ pwd\r\n\x1b[32m{path}\x1b[0m\r\n$ "),
        );
        let mut parser = lock(&term);
        // Output may arrive in several reads, split even inside an escape.
        parser.process(b"\x1b[3");
        reflow::resize(&mut parser, 4, 20);
        assert_eq!(parser.screen().contents(), format!("$ pwd\n{path}\n$ "));
        assert_eq!(parser.screen().cursor_position(), (3, 2));
        assert!(parser.screen().bracketed_paste());
        assert_eq!(
            parser.screen().cell(2, 0).unwrap().fgcolor(),
            vt100::Color::Idx(2)
        );
        parser.process(b"1mX");
        assert_eq!(
            parser.screen().cell(3, 2).unwrap().fgcolor(),
            vt100::Color::Idx(1)
        );
        reflow::resize(&mut parser, 6, 48);
        assert_eq!(parser.screen().contents(), format!("$ pwd\n{path}\n$ X"));
        assert_eq!(parser.screen().cursor_position(), (2, 3));
    }

    #[test]
    fn reflow_preserves_tab_columns_wide_characters_and_scrollback() {
        let term = terminal(3, 48, "old\r\nsecond\r\nA\tB\tCafé 🌱 flowers in May\r\n$ ");
        {
            let mut parser = lock(&term);
            reflow::resize(&mut parser, 3, 24);
            assert_eq!(
                parser.screen().contents(),
                "A       B       Café 🌱 flowers in May\n$ "
            );
        }
        assert_eq!(picture(&term).history, 2);
        scroll(&term, 2);
        assert_eq!(picture(&term).rows[0..2], ["old", "second"]);
    }

    #[test]
    fn resizing_while_reading_keeps_the_first_visible_history_line() {
        let term = terminal(4, 40, "1\r\n2\r\n3\r\n4\r\n5\r\n6\r\n7\r\n8");
        scroll(&term, 2);
        assert_eq!(picture(&term).rows[0], "3");
        reflow::resize(&mut lock(&term), 3, 28);
        assert_eq!(picture(&term).rows, ["3", "4", "5"]);
        reflow::resize(&mut lock(&term), 5, 40);
        assert_eq!(picture(&term).rows, ["3", "4", "5", "6", "7"]);
        scroll(&term, -i32::MAX);
        assert_eq!(picture(&term).rows.last().unwrap(), "8");
    }

    #[test]
    fn full_screen_programs_keep_their_grid_on_resize() {
        for mode in ["\x1b[?1049h", "\x1b[?25l", "\x1b[?1000h"] {
            let term = terminal(4, 40, &format!("{mode}123456789012345678901234\r\nmenu"));
            reflow::resize(&mut lock(&term), 4, 20);
            assert_eq!(picture(&term).rows[1], "menu");
        }
    }

    #[test]
    fn a_plain_screen_sends_no_colours() {
        let screen = picture(&terminal(3, 20, "$ ls\r\nnotes.txt"));
        assert_eq!(screen.rows, ["$ ls", "notes.txt", ""]);
        assert_eq!(screen.styles, Vec::<Vec<ConsoleRun>>::new());
        assert_eq!(screen.cursor, Some((1, 9)));
        assert_eq!((screen.history, screen.scrolled), (0, 0));
    }

    #[test]
    fn colours_follow_the_text_they_belong_to() {
        // "ok" in green, then plain, then "bad" bold on a true-colour background.
        let printed = "\u{1b}[32mok\u{1b}[0m and \u{1b}[1;48;2;10;20;30mbad\u{1b}[0m";
        let screen = picture(&terminal(2, 20, printed));
        assert_eq!(screen.rows[0], "ok and bad");
        let plain = ConsoleStyle::default();
        assert_eq!(
            screen.styles[0],
            [
                ConsoleRun {
                    chars: 2,
                    style: ConsoleStyle {
                        fg: ConsoleColor::Indexed(2),
                        ..plain
                    }
                },
                ConsoleRun {
                    chars: 5,
                    style: plain
                },
                ConsoleRun {
                    chars: 3,
                    style: ConsoleStyle {
                        bg: ConsoleColor::Rgb(10, 20, 30),
                        bold: true,
                        ..plain
                    }
                },
            ]
        );
        assert_eq!(screen.styles[1], []);
    }

    #[test]
    fn a_coloured_bar_keeps_its_spaces() {
        // A status bar: spaces on a blue background must not be trimmed away as blank.
        let screen = picture(&terminal(1, 10, "\u{1b}[44mab   \u{1b}[0m"));
        assert_eq!(screen.rows[0], "ab");
        assert_eq!(screen.styles[0].iter().map(|run| run.chars).sum::<u16>(), 5);
    }

    #[test]
    fn what_a_program_asks_of_the_keyboard_is_passed_on() {
        let plain = picture(&terminal(2, 20, "$ "));
        assert!(!plain.application_cursor && !plain.bracketed_paste);
        // An editor starting up asks for both; leaving it gives them back.
        let editing = picture(&terminal(2, 20, "\u{1b}[?1h\u{1b}[?2004h"));
        assert!(editing.application_cursor && editing.bracketed_paste);
        let left = picture(&terminal(
            2,
            20,
            "\u{1b}[?1h\u{1b}[?2004h\u{1b}[?1l\u{1b}[?2004l",
        ));
        assert!(!left.application_cursor && !left.bracketed_paste);
    }

    #[test]
    fn a_wide_character_counts_once() {
        let screen = picture(&terminal(1, 10, "\u{1b}[31m日本\u{1b}[0m!"));
        assert_eq!(screen.rows[0], "日本!");
        assert_eq!(screen.styles[0][0].chars, 2);
    }

    #[test]
    fn every_bell_a_program_rings_is_counted() {
        let parser = terminal(4, 20, "one\x07two\x07");
        assert_eq!(lock(&parser).callbacks().bells, 2);
        // The bell that ends a title is part of the title, not a ring.
        let parser = terminal(4, 20, "\x1b]0;busy\x07");
        assert_eq!(lock(&parser).callbacks().bells, 0);
        assert_eq!(lock(&parser).callbacks().title, "busy");
    }

    #[test]
    fn the_title_a_program_sets_is_kept_short_and_clean() {
        let long = "x".repeat(500);
        let screen = picture(&terminal(
            1,
            10,
            &format!("\u{1b}]0;build\u{7}\u{1b}]2;{long}\u{7}"),
        ));
        assert_eq!(screen.title.chars().count(), MAX_TITLE_CHARS);
        let screen = picture(&terminal(1, 10, "\u{1b}]0;npm run dev\u{7}"));
        assert_eq!(screen.title, "npm run dev");
    }

    #[test]
    fn earlier_output_can_be_scrolled_back_to_and_typing_returns() {
        let printed = (1..=10)
            .map(|line| format!("line {line}\r\n"))
            .collect::<Vec<_>>()
            .concat();
        let parser = terminal(3, 20, &printed);
        let newest = picture(&parser);
        assert_eq!(newest.rows, ["line 9", "line 10", ""]);
        assert_eq!((newest.history, newest.scrolled), (8, 0));
        scroll(&parser, 2);
        let back = picture(&parser);
        assert_eq!(back.rows, ["line 7", "line 8", "line 9"]);
        assert_eq!(back.scrolled, 2);
        assert_eq!(back.cursor, None, "no cursor in earlier output");
        scroll(&parser, 100);
        assert_eq!(picture(&parser).rows[0], "line 1");
        assert_eq!(picture(&parser).scrolled, 8);
        scroll(&parser, -100);
        assert_eq!(picture(&parser).scrolled, 0);
        assert!(picture(&parser).cursor.is_some());
    }
}
