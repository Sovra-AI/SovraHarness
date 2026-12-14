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
use sovra_core::code::console::{ConsoleScreen, MAX_INPUT_BYTES, clamp_size};

use super::Events;
use super::turn::lock;

/// Lines kept above the screen.
const SCROLLBACK: usize = 1_000;
/// How often the page hears about a busy screen.
const FRAME: Duration = Duration::from_millis(40);

/// One open terminal. Closing (or dropping) it ends the shell and its tasks.
pub(super) struct Console {
    master: Mutex<Box<dyn MasterPty + Send>>,
    writer: Mutex<Box<dyn std::io::Write + Send>>,
    child: Arc<Mutex<Box<dyn Child + Send + Sync>>>,
    parser: Arc<Mutex<vt100::Parser>>,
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

/// What the screen shows now.
fn picture(parser: &Mutex<vt100::Parser>) -> ConsoleScreen {
    let parser = lock(parser);
    let screen = parser.screen();
    let (_, cols) = screen.size();
    let rows = screen
        .rows(0, cols.get())
        .map(|row| row.trim_end().to_owned())
        .collect();
    ConsoleScreen {
        rows,
        cursor: (!screen.hide_cursor()).then(|| screen.cursor_position()),
        cols: cols.get(),
        title: String::new(),
        ended: None,
    }
}

impl Console {
    /// Starts the person's shell in `folder` and begins sending its screen.
    pub(super) fn open(
        folder: &Path,
        cols: u16,
        rows: u16,
        session_id: String,
        events: Events,
        spawner: &tokio::runtime::Handle,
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
        let mut command = CommandBuilder::new_default_prog();
        command.cwd(folder);
        command.env("TERM", "xterm-256color");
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
        let parser = Arc::new(Mutex::new(vt100::Parser::new(
            size(rows),
            size(cols),
            SCROLLBACK,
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
        let showing = spawner.spawn({
            let (parser, child) = (Arc::clone(&parser), Arc::clone(&child));
            async move {
                let send = |screen: ConsoleScreen| {
                    events.send(Event::Code(CodeEvent::Console {
                        session_id: session_id.clone(),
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
                let status = lock(&child).try_wait().ok().flatten();
                let mut screen = picture(&parser);
                screen.cursor = None;
                screen.ended = Some(match status {
                    Some(status) if !status.success() => {
                        format!("The shell ended with code {}.", status.exit_code())
                    }
                    _ => "The shell ended.".to_owned(),
                });
                let _ = send(screen).await;
            }
        });
        Ok(Self {
            master: Mutex::new(pair.master),
            writer: Mutex::new(writer),
            child,
            parser,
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
        let mut writer = lock(&self.writer);
        writer
            .write_all(data.as_bytes())
            .and_then(|()| writer.flush())
            .map_err(|_| "The terminal has ended. Start it again.".to_owned())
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

impl Drop for Console {
    fn drop(&mut self) {
        // Ends the shell and every program it started in the terminal.
        let _ = lock(&self.child).kill();
        for task in &self.tasks {
            task.abort();
        }
    }
}
