//! The one connection between Sovra and the helper in its Chrome window.
//!
//! Chrome starts the small relay program, which joins the private socket here.
//! Setup is finished when that has happened, not when files were written: a
//! window nobody can reach looks the same as a working one from outside.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use sovra_core::chrome_helper::{
    ChromeAction, ChromeControl, ChromeFuture, ChromeStatus, ELSEWHERE_GUIDE, SetupGap,
    next_setup_step,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::sync::{Mutex, mpsc, oneshot, watch};

use super::{ChromePaths, chrome_installed, load, platform_paths, prepare_with, user_home};

const MAX_OUTGOING_FRAME: usize = 64 * 1024;
const MAX_INCOMING_FRAME: usize = 2 * 1024 * 1024;
/// Longer than the helper waits between tries while Sovra was closed.
const RECONNECT: Duration = Duration::from_secs(8);
const FIRST_CONNECT: Duration = Duration::from_secs(15);
const ANSWER: Duration = Duration::from_secs(55);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Link {
    Waiting,
    Connected,
    /// Another running Sovra owns the socket.
    Elsewhere,
}

enum Fault {
    /// What the helper, or a missing part, said.
    Said(String),
    /// The window went away before it answered.
    Lost,
}

struct Job {
    action: ChromeAction,
    reply: oneshot::Sender<Result<String, Fault>>,
}

#[derive(Debug, Clone)]
pub(crate) struct Chrome {
    tx: mpsc::Sender<Job>,
    link: watch::Receiver<Link>,
    /// One launch at a time: installing and a first task can arrive together.
    launching: Arc<Mutex<()>>,
    /// This Sovra has checked that the open window runs its own helper, and not
    /// one from the version before an update.
    checked: Arc<AtomicBool>,
    home: PathBuf,
}

pub(crate) fn start(handle: &tokio::runtime::Handle) -> Arc<Chrome> {
    Arc::new(start_at(handle, runtime_dir(), user_home()))
}

fn start_at(handle: &tokio::runtime::Handle, dir: PathBuf, home: PathBuf) -> Chrome {
    let (tx, rx) = mpsc::channel(4);
    let (state, link) = watch::channel(Link::Waiting);
    drop(handle.spawn(serve(dir, rx, state)));
    Chrome {
        tx,
        link,
        launching: Arc::new(Mutex::new(())),
        checked: Arc::new(AtomicBool::new(false)),
        home,
    }
}

impl ChromeControl for Chrome {
    fn perform(&self, action: ChromeAction) -> ChromeFuture {
        let chrome = self.clone();
        Box::pin(async move { chrome.run(action).await })
    }
}

impl Chrome {
    /// Opens the window with the helper and waits until it has joined.
    pub(crate) async fn setup(&self) -> ChromeStatus {
        let _one = self.launching.lock().await;
        let current = self
            .blocking(|paths| super::helper_is_current(&paths.stage_dir))
            .await
            .unwrap_or(false);
        let status = self.open_window(current).await;
        self.checked
            .store(status.gap == SetupGap::Ready, Ordering::Relaxed);
        status
    }

    async fn open_window(&self, current: bool) -> ChromeStatus {
        if current && self.joined(Duration::ZERO).await {
            return ChromeStatus::from_step(next_setup_step(true, true, true));
        }
        if *self.link.borrow() == Link::Elsewhere {
            return unreachable_status(ELSEWHERE_GUIDE);
        }
        // A window left open while Sovra was closed joins again by itself, and
        // keeps the person's tabs.
        let open = self
            .blocking(|paths| {
                // Sovra may have moved since that window opened.
                if let Err(error) = super::write_host(&paths.relay, &paths.config_dir) {
                    tracing::warn!(%error, "could not connect the Chrome helper");
                }
                load::window_open(&paths.config_dir)
            })
            .await
            .unwrap_or(false);
        if current && open && self.joined(RECONNECT).await {
            return ChromeStatus::from_step(next_setup_step(true, true, true));
        }
        for _ in 0..2 {
            let Some(status) = self
                .blocking(|paths| {
                    load::close_window(&paths.config_dir);
                    prepare_with(&paths, |_| {})
                })
                .await
            else {
                break;
            };
            if status.gap == SetupGap::Chrome {
                return status;
            }
            // The window that was closed has left by now: loading the new one
            // takes longer than noticing that the old connection ended.
            if status.gap == SetupGap::Ready && self.joined(FIRST_CONNECT).await {
                return status;
            }
            tracing::warn!(gap = ?status.gap, "the Chrome window opened without joining Sovra");
        }
        ChromeStatus::from_step(next_setup_step(true, true, false))
    }

    pub(crate) async fn run_with_screenshot(
        &self,
        action: ChromeAction,
    ) -> Result<super::ChromeStepOutput, String> {
        self.run_raw(action).await.map(super::extract_screenshot)
    }

    async fn run(&self, action: ChromeAction) -> Result<String, String> {
        self.run_with_screenshot(action)
            .await
            .map(|output| output.page_json)
    }

    async fn run_raw(&self, action: ChromeAction) -> Result<String, String> {
        // Nothing to stop, and stopping must not open a window.
        if action == ChromeAction::Stop && *self.link.borrow() != Link::Connected {
            return Ok(r#"{"stopped":true}"#.to_owned());
        }
        for attempt in 0..2 {
            self.ready().await?;
            match self.send(action.clone()).await {
                Ok(result) => return Ok(result),
                Err(Fault::Said(message)) => return Err(message),
                // A click may have happened already; only these are safe twice.
                Err(Fault::Lost)
                    if attempt == 0
                        && matches!(action, ChromeAction::Open(_) | ChromeAction::Snapshot) => {}
                Err(Fault::Lost) => break,
            }
        }
        Err("The Sovra Chrome window closed before it finished. Open the page again.".to_owned())
    }

    async fn ready(&self) -> Result<(), String> {
        if *self.link.borrow() == Link::Connected && self.checked.load(Ordering::Relaxed) {
            return Ok(());
        }
        // Asking for a page does not add a browser. Installing does.
        let installed = self.blocking(|paths| chrome_installed(&paths)).await;
        if installed != Some(true) {
            return Err(
                "Google Chrome is not set up yet. Open Plugins and choose Install Chrome."
                    .to_owned(),
            );
        }
        let status = self.setup().await;
        if status.gap == SetupGap::Ready {
            Ok(())
        } else {
            Err(status.guide)
        }
    }

    async fn send(&self, action: ChromeAction) -> Result<String, Fault> {
        let (reply, incoming) = oneshot::channel();
        self.tx
            .send(Job { action, reply })
            .await
            .map_err(|_| Fault::Lost)?;
        incoming.await.unwrap_or(Err(Fault::Lost))
    }

    async fn joined(&self, limit: Duration) -> bool {
        let mut link = self.link.clone();
        tokio::time::timeout(limit, link.wait_for(|link| *link == Link::Connected))
            .await
            .is_ok_and(|found| found.is_ok())
    }

    async fn blocking<T: Send + 'static>(
        &self,
        work: impl FnOnce(ChromePaths) -> T + Send + 'static,
    ) -> Option<T> {
        let paths = platform_paths(&self.home);
        tokio::task::spawn_blocking(move || work(paths)).await.ok()
    }
}

fn unreachable_status(guide: &str) -> ChromeStatus {
    ChromeStatus {
        guide: guide.to_owned(),
        ..ChromeStatus::from_step(next_setup_step(true, true, false))
    }
}

pub(super) fn runtime_dir() -> PathBuf {
    std::env::var_os("SOVRA_CHROME_RUNTIME_DIR").map_or_else(
        || {
            let uid = nix::unistd::Uid::current().as_raw();
            PathBuf::from(format!("/tmp/sovra-chrome-{uid}"))
        },
        PathBuf::from,
    )
}

async fn serve(dir: PathBuf, mut jobs: mpsc::Receiver<Job>, state: watch::Sender<Link>) {
    // Held for as long as this Sovra listens. When another one has it, keep
    // trying: that one can close while this one stays open.
    let (_lock, listener) = loop {
        match listen(&dir) {
            Ok(Some(ready)) => break ready,
            Ok(None) => {
                state.send_if_modified(|link| {
                    std::mem::replace(link, Link::Elsewhere) != Link::Elsewhere
                });
            }
            Err(error) => tracing::warn!(%error, "Chrome helper could not listen"),
        }
        tokio::select! {
            () = tokio::time::sleep(Duration::from_secs(2)) => {}
            job = jobs.recv() => {
                let Some(job) = job else { return };
                let _ = job.reply.send(Err(Fault::Said(ELSEWHERE_GUIDE.to_owned())));
            }
        }
    };
    state.send_replace(Link::Waiting);
    let mut peer: Option<UnixStream> = None;
    loop {
        tokio::select! {
            accepted = listener.accept() => match accepted {
                // The newest window is the one that is open.
                Ok((mut stream, _)) => {
                    if write_frame(&mut stream, &serde_json::json!({"ready": true})).await.is_ok() {
                        peer = Some(stream);
                        tracing::info!("the Chrome window joined");
                    }
                }
                Err(error) => {
                    tracing::warn!(%error, "Chrome helper missed a connection");
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
            },
            () = gone(&mut peer) => {
                peer = None;
                tracing::info!("the Chrome window left");
            }
            job = jobs.recv() => {
                let Some(job) = job else { break };
                peer = dispatch(peer, job).await;
            }
        }
        let link = if peer.is_some() {
            Link::Connected
        } else {
            Link::Waiting
        };
        state.send_if_modified(|current| std::mem::replace(current, link) != link);
    }
}

type Listening = (std::fs::File, tokio::net::UnixListener);

/// `None` when another running Sovra is listening.
fn listen(dir: &std::path::Path) -> std::io::Result<Option<Listening>> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(dir.join("bridge.lock"))?;
    if fs2::FileExt::try_lock_exclusive(&lock).is_err() {
        return Ok(None);
    }
    let socket = dir.join("bridge.sock");
    let _ = std::fs::remove_file(&socket);
    Ok(Some((lock, tokio::net::UnixListener::bind(&socket)?)))
}

/// Resolves when an idle window closes. It never speaks first, so any bytes
/// here are out of step with a request and end the connection too.
async fn gone(peer: &mut Option<UnixStream>) {
    match peer {
        Some(stream) => {
            let _ = stream.read(&mut [0_u8; 1]).await;
        }
        None => std::future::pending().await,
    }
}

async fn dispatch(peer: Option<UnixStream>, job: Job) -> Option<UnixStream> {
    let Some(mut stream) = peer else {
        let _ = job.reply.send(Err(Fault::Lost));
        return None;
    };
    let id = format!("{:x}", next_id());
    if write_frame(&mut stream, &action_message(&id, &job.action))
        .await
        .is_err()
    {
        let _ = job.reply.send(Err(Fault::Lost));
        return None;
    }
    let (answer, keep) = match tokio::time::timeout(ANSWER, read_frame(&mut stream)).await {
        Ok(Ok(value)) if value.get("id").and_then(|item| item.as_str()) == Some(id.as_str()) => {
            let answer = match value.get("error").and_then(|item| item.as_str()) {
                Some(error) => Err(Fault::Said(error.to_owned())),
                None => Ok(value
                    .get("result")
                    .map_or_else(|| value.to_string(), ToString::to_string)),
            };
            (answer, true)
        }
        Ok(Ok(_)) | Err(_) => (
            Err(Fault::Said(
                "The page took too long. Try opening it again.".to_owned(),
            )),
            false,
        ),
        Ok(Err(_)) => (Err(Fault::Lost), false),
    };
    let _ = job.reply.send(answer);
    keep.then_some(stream)
}

fn next_id() -> u64 {
    use std::sync::atomic::AtomicU64;
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

fn action_message(id: &str, action: &ChromeAction) -> serde_json::Value {
    match action {
        ChromeAction::Open(url) => serde_json::json!({"id": id, "action": "open", "url": url}),
        ChromeAction::Snapshot => serde_json::json!({"id": id, "action": "snapshot"}),
        ChromeAction::Click(field) => {
            serde_json::json!({"id": id, "action": "click", "ref": field})
        }
        ChromeAction::Fill {
            field,
            text,
            submit,
        } => {
            serde_json::json!({"id": id, "action": "fill", "ref": field, "text": text, "submit": submit})
        }
        ChromeAction::Scroll(direction) => {
            serde_json::json!({"id": id, "action": "scroll", "direction": direction})
        }
        ChromeAction::Stop => serde_json::json!({"id": id, "action": "stop"}),
    }
}

async fn write_frame(stream: &mut UnixStream, message: &serde_json::Value) -> std::io::Result<()> {
    let payload = serde_json::to_vec(message).map_err(std::io::Error::other)?;
    if payload.is_empty() || payload.len() > MAX_OUTGOING_FRAME {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "message exceeds the bridge size limit",
        ));
    }
    let size = u32::try_from(payload.len())
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    stream.write_all(&size.to_ne_bytes()).await?;
    stream.write_all(&payload).await?;
    stream.flush().await
}

async fn read_frame(stream: &mut UnixStream) -> std::io::Result<serde_json::Value> {
    let mut header = [0_u8; 4];
    stream.read_exact(&mut header).await?;
    let size = usize::try_from(u32::from_ne_bytes(header))
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    if size == 0 || size > MAX_INCOMING_FRAME {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "invalid message size",
        ));
    }
    let mut payload = vec![0_u8; size];
    stream.read_exact(&mut payload).await?;
    serde_json::from_slice(&payload).map_err(std::io::Error::other)
}

#[cfg(test)]
mod tests;
