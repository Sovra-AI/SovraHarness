//! The Code page's terminal: the person's own shell in the project folder, run in a
//! pseudo-terminal (`ConPTY` on Windows) as `OpenCode`'s terminal pane. A blocking
//! task reads what the shell prints; an owned task feeds it to the screen model and
//! sends the page a picture of the screen at most once a frame.

use std::io::{Read as _, Write as _};
use std::num::NonZeroU16;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use sovra_core::Event;
use sovra_core::code::CodeEvent;
use sovra_core::code::console::{
    ConsoleColor, ConsoleScreen, ConsoleStyle, HISTORY_LINES, MAX_INPUT_BYTES, clamp_size,
    push_run, scroll_to, trim_runs,
};

use super::Events;
use super::turn::lock;

/// Most characters of a window title kept: a program may send any length.
const MAX_TITLE_CHARS: usize = 120;

/// Keeps the title a program gives its terminal (`ESC ] 0 ; title BEL`).
#[derive(Debug, Default)]
struct Title(String);

impl vt100::Callbacks for Title {
    fn set_window_title(&mut self, _: &mut vt100::Screen, title: &[u8]) {
        self.0 = String::from_utf8_lossy(title)
            .chars()
            .filter(|c| !c.is_control())
            .take(MAX_TITLE_CHARS)
            .collect();
    }
}

type Parser = vt100::Parser<Title>;
/// How often the page hears about a busy screen.
const FRAME: Duration = Duration::from_millis(40);

/// One open terminal. Closing (or dropping) it ends the shell and its tasks.
pub(super) struct Console {
    master: Mutex<Box<dyn MasterPty + Send>>,
    writer: Mutex<Box<dyn std::io::Write + Send>>,
    child: Arc<Mutex<Box<dyn Child + Send + Sync>>>,
    parser: Arc<Mutex<Parser>>,
    /// Set when the terminal is closed, so the task that shows the screen says no
    /// more about it: a screen sent after "closed" would bring it back on the page.
    closed: Arc<std::sync::atomic::AtomicBool>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}

impl std::fmt::Debug for Console {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Console").finish_non_exhaustive()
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
        cursor: (!screen.hide_cursor() && scrolled == 0).then(|| screen.cursor_position()),
        cols: cols.get(),
        title: parser.callbacks().0.clone(),
        application_cursor: screen.application_cursor(),
        bracketed_paste: screen.bracketed_paste(),
        ended: None,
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
/// sign-in, which asks its questions and ends.
pub(super) struct Program {
    pub(super) command: std::ffi::OsString,
    pub(super) args: Vec<std::ffi::OsString>,
    /// The person's login-shell settings, so the program finds what it would find
    /// in their own terminal.
    pub(super) variables: Vec<(std::ffi::OsString, std::ffi::OsString)>,
    /// Called once when the program ends by itself, with whether it said it worked.
    /// Not called when the terminal is closed first.
    pub(super) after: Box<dyn FnOnce(bool) + Send>,
}

impl Console {
    /// Starts the person's shell in `folder` and begins sending its screen.
    pub(super) fn open(
        folder: &Path,
        cols: u16,
        rows: u16,
        session_id: String,
        console: u32,
        events: Events,
        spawner: &tokio::runtime::Handle,
    ) -> Result<Self, String> {
        Self::start(
            folder, cols, rows, session_id, console, events, spawner, None,
        )
    }

    /// Runs `program` in `folder` instead of a shell; otherwise as [`Self::open`].
    pub(super) fn run(
        program: Program,
        folder: &Path,
        cols: u16,
        rows: u16,
        session_id: String,
        events: Events,
        spawner: &tokio::runtime::Handle,
    ) -> Result<Self, String> {
        Self::start(
            folder,
            cols,
            rows,
            session_id,
            sovra_core::code::console::FIRST,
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
        let (mut command, after) = match program {
            Some(program) => {
                let mut command = CommandBuilder::new(&program.command);
                command.args(program.args);
                for (key, value) in &program.variables {
                    command.env(key, value);
                }
                (command, Some(program.after))
            }
            None => (shell(), None),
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
        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|error| failed(&error))?;
        let writer = pair.master.take_writer().map_err(|error| failed(&error))?;
        let parser = Arc::new(Mutex::new(vt100::Parser::new_with_callbacks(
            size(rows),
            size(cols),
            HISTORY_LINES,
            Title::default(),
        )));
        let child = Arc::new(Mutex::new(child));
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
        let showing = spawner.spawn({
            let (parser, child) = (Arc::clone(&parser), Arc::clone(&child));
            let closed = Arc::clone(&closed);
            async move {
                let send = |screen: ConsoleScreen| {
                    events.send(Event::Code(CodeEvent::Console {
                        session_id: session_id.clone(),
                        console,
                        screen: Some(screen),
                    }))
                };
                while let Ok(first) = printed.recv().await {
                    lock(&parser).process(&first);
                    // Whatever else arrives within a frame goes into the same picture.
                    let frame = tokio::time::sleep(FRAME);
                    tokio::pin!(frame);
                    loop {
                        tokio::select! {
                            () = &mut frame => break,
                            more = printed.recv() => match more {
                                Ok(more) => lock(&parser).process(&more),
                                Err(_) => break,
                            },
                        }
                    }
                    let _ = send(picture(&parser)).await;
                }
                // The PTY can close before the login process exits. Wait for its
                // actual result without holding the lock needed by Close.
                let status = loop {
                    if closed.load(std::sync::atomic::Ordering::SeqCst) {
                        return;
                    }
                    let result = lock(&child).try_wait();
                    match result {
                        Ok(None) if after.is_some() => tokio::time::sleep(FRAME).await,
                        Ok(status) => break status,
                        Err(_) => break None,
                    }
                };
                let mut screen = picture(&parser);
                screen.cursor = None;
                let worked = status
                    .as_ref()
                    .is_some_and(portable_pty::ExitStatus::success);
                screen.ended = Some(match (&status, &after) {
                    (Some(status), None) if !worked => {
                        format!("The shell ended with code {}.", status.exit_code())
                    }
                    (_, None) => "The shell ended.".to_owned(),
                    (Some(status), Some(_)) if !worked => {
                        format!("It ended with code {}.", status.exit_code())
                    }
                    (Some(_), Some(_)) => "It has finished.".to_owned(),
                    (None, Some(_)) => "Couldn’t confirm the sign-in result.".to_owned(),
                });
                let _ = send(screen).await;
                if let Some(after) = after {
                    after(worked);
                }
            }
        });
        Ok(Self {
            master: Mutex::new(pair.master),
            writer: Mutex::new(writer),
            child,
            parser,
            closed,
            tasks: vec![reading, showing],
        })
    }

    pub(super) fn screen(&self) -> ConsoleScreen {
        picture(&self.parser)
    }

    /// Types `data` into the shell.
    pub(super) fn input(&self, data: &str) -> Result<(), String> {
        if data.len() > MAX_INPUT_BYTES {
            return Err("That is too much to type into the terminal at once.".to_owned());
        }
        // Typing is about the newest output: come back to it, as terminals do.
        lock(&self.parser).screen_mut().set_scrollback(0);
        let mut writer = lock(&self.writer);
        writer
            .write_all(data.as_bytes())
            .and_then(|()| writer.flush())
            .map_err(|_| "The terminal has ended. Start it again.".to_owned())
    }

    /// Moves the view `lines` up (or down when negative) through earlier output.
    pub(super) fn scroll(&self, lines: i32) -> ConsoleScreen {
        scroll(&self.parser, lines);
        picture(&self.parser)
    }

    pub(super) fn resize(&self, cols: u16, rows: u16) -> Result<(), String> {
        let (cols, rows) = clamp_size(cols, rows);
        lock(&self.master)
            .resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|error| format!("The terminal could not be resized: {error}."))?;
        lock(&self.parser).set_size(size(rows), size(cols));
        Ok(())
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
        // Quiet first: ending the shell closes its output, which the task that
        // shows the screen would otherwise report as the shell ending by itself.
        self.closed.store(true, std::sync::atomic::Ordering::SeqCst);
        for task in &self.tasks {
            task.abort();
        }
        // Ends the shell and every program it started in the terminal.
        let _ = lock(&self.child).kill();
    }
}

#[cfg(test)]
mod tests {
    use sovra_core::code::console::ConsoleRun;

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
                    after: Box::new(move |worked| {
                        let _ = ended.try_send(worked);
                    }),
                },
                folder.path(),
                80,
                10,
                "sign-in:grok".into(),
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

    fn terminal(rows: u16, cols: u16, printed: &str) -> Mutex<Parser> {
        let mut parser = vt100::Parser::new_with_callbacks(
            size(rows),
            size(cols),
            HISTORY_LINES,
            Title::default(),
        );
        parser.process(printed.as_bytes());
        Mutex::new(parser)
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
