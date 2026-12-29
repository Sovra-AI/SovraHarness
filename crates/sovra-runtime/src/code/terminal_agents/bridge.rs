//! Local CLI permission bridge. Both ends verify Unix peer credentials before
//! sending data. The hook client exits silently on any failure or timeout so
//! that the CLI's normal permission checks remain in charge.
use super::{CodeConfig, News, Pending, discovery};
use async_channel::Sender;
use nix::unistd::{Gid, Group, Uid, User};
use sha2::{Digest, Sha256};
use sovra_core::code::terminal_agents::{Approval, Provider, Setup, Snapshot, hooks, settings};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{UnixListener, UnixStream},
    sync::oneshot,
    task::{JoinHandle, JoinSet},
    time::timeout,
};

const KINDS: [Provider; 3] = [Provider::Claude, Provider::Codex, Provider::Antigravity];
const FAILED: &str =
    "Couldn’t update the helper’s settings safely. Check its permissions and try again.";
const UNAVAILABLE: &str = "Couldn’t connect terminal approvals. Answer in the original terminal.";
const MAX_FILE: u64 = 1_048_576;

// With a private login group and umask 002, a user's CLI creates 0775
// directories and 0664 files. Refuse shared groups and world-writable paths.
// The socket directory always requires owner-only access.
fn private_login_group(gid: u32) -> bool {
    if Gid::effective().as_raw() != gid {
        return false;
    }
    let Ok(Some(user)) = User::from_uid(Uid::effective()) else {
        return false;
    };
    user.gid.as_raw() == gid
        && Group::from_gid(user.gid).is_ok_and(|group| {
            group.is_some_and(|group| {
                group.name == user.name && group.mem.iter().all(|member| member == &user.name)
            })
        })
}

fn safe_settings_access(info: &fs::Metadata) -> bool {
    info.uid() == Uid::effective().as_raw()
        && info.mode() & 0o002 == 0
        && (info.mode() & 0o020 == 0 || private_login_group(info.gid()))
}

fn owned_folder(folder: &Path, private: bool) -> bool {
    fs::symlink_metadata(folder).is_ok_and(|m| {
        m.is_dir()
            && if private {
                m.uid() == Uid::effective().as_raw() && m.mode() & 0o777 == 0o700
            } else {
                safe_settings_access(&m)
            }
    })
}

fn read_settings(path: &Path) -> io::Result<Option<Vec<u8>>> {
    let mut file = match fs::OpenOptions::new()
        .read(true)
        .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
        .open(path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let info = file.metadata()?;
    if !info.is_file() || !safe_settings_access(&info) || info.nlink() != 1 || info.len() > MAX_FILE
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = Vec::new();
    Read::by_ref(&mut file)
        .take(MAX_FILE + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FILE {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(Some(bytes))
}

fn quote(path: &Path) -> Option<String> {
    let path = path.to_str()?;
    (!path.chars().any(char::is_control)).then(|| format!("'{}'", path.replace('\'', "'\"'\"'")))
}

struct Registration {
    file: PathBuf,
    command: String,
}

pub(super) struct Config {
    registrations: BTreeMap<Provider, Registration>,
    socket: PathBuf,
}

impl Config {
    fn new(code: &CodeConfig, claude: &Path) -> Option<Self> {
        let home = code.home.as_ref()?;
        let codex = code
            .variables
            .get("CODEX_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home.join(".codex"));
        let exe = quote(&std::env::current_exe().ok()?)?;
        // A long data path may exceed sockaddr_un. A per-profile private
        // directory prevents different development windows sharing a listener.
        let hash = Sha256::digest(code.directory.as_os_str().as_encoded_bytes());
        let digest = format!("{:032x}", u128::from_be_bytes(hash[..16].try_into().ok()?));
        let socket = Path::new("/tmp")
            .join(format!("sovra-{}-{}", Uid::effective(), &digest[..24]))
            .join("approval.sock");
        let endpoint = quote(&socket)?;
        let registrations = [
            (Provider::Claude, claude.join("settings.json")),
            (Provider::Codex, codex.join("hooks.json")),
            (
                Provider::Antigravity,
                home.join(".gemini/config/hooks.json"),
            ),
        ]
        .into_iter()
        .map(|(kind, file)| {
            let command = format!("{exe} --terminal-agent-hook {} {endpoint}", kind.program());
            (kind, Registration { file, command })
        })
        .collect();
        Some(Self {
            registrations,
            socket,
        })
    }

    pub(super) fn status(&self) -> Vec<Setup> {
        self.registrations
            .iter()
            .map(|(&provider, r)| Setup {
                provider,
                enabled: read_settings(&r.file)
                    .ok()
                    .flatten()
                    .is_some_and(|bytes| settings::enabled(provider, &bytes, &r.command)),
            })
            .collect()
    }

    fn update(&self, kind: Provider, enable: bool) -> Result<String, String> {
        let r = self.registrations.get(&kind).ok_or(UNAVAILABLE)?;
        let parent = r.file.parent().ok_or(FAILED)?;
        if enable {
            fs::DirBuilder::new()
                .mode(0o700)
                .recursive(true)
                .create(parent)
                .map_err(|_| FAILED)?;
        }
        if !owned_folder(parent, false) {
            return Err(FAILED.into());
        }
        let lock = fs::File::open(parent).map_err(|_| FAILED)?;
        lock.try_lock().map_err(|_| FAILED)?;
        let original = read_settings(&r.file).map_err(|_| FAILED)?;
        if let Some(bytes) = settings::update(
            kind,
            original.as_deref().unwrap_or_default(),
            &r.command,
            enable,
        )? {
            let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(|_| FAILED)?;
            temp.write_all(&bytes)
                .and_then(|()| temp.as_file().sync_all())
                .map_err(|_| FAILED)?;
            if read_settings(&r.file).map_err(|_| FAILED)? != original {
                return Err(
                    "The settings changed. Review the helper’s settings and try again.".into(),
                );
            }
            if original.is_none() {
                temp.persist_noclobber(&r.file).map_err(|_| FAILED)?;
            } else {
                temp.persist(&r.file).map_err(|_| FAILED)?;
            }
        }
        let name = kind.label();
        Ok(if enable {
            format!(
                "Added the {name} hook. Check /hooks in the terminal and trust it if asked. Restart the helper if it hasn’t loaded the hook."
            )
        } else {
            format!("Removed the {name} approval hook. Restart the helper to reload its settings.")
        })
    }
}

pub(super) struct Hooks {
    pub(super) config: Arc<Config>,
    news: Sender<News>,
    listener: Option<JoinHandle<()>>,
    saving: Option<JoinHandle<()>>,
}

impl Hooks {
    pub(super) fn new(code: &CodeConfig, claude: &Path, news: Sender<News>) -> Option<Self> {
        Some(Self {
            config: Arc::new(Config::new(code, claude)?),
            news,
            listener: None,
            saving: None,
        })
    }

    pub(super) fn configure(&mut self, provider: Provider, enable: bool) -> Result<(), String> {
        if self.saving.as_ref().is_some_and(|j| !j.is_finished()) {
            return Err("Wait for the settings change to finish.".into());
        }
        let config = self.config.clone();
        let news = self.news.clone();
        self.saving = Some(tokio::runtime::Handle::current().spawn(async move {
            let result = tokio::task::spawn_blocking(move || config.update(provider, enable))
                .await
                .unwrap_or_else(|_| Err(FAILED.into()));
            let _ = news.send(News::Configured(provider, enable, result)).await;
        }));
        Ok(())
    }

    pub(super) fn listen(&mut self, enabled: bool) -> Result<(), String> {
        if !enabled {
            self.close();
            return Ok(());
        }
        if self
            .listener
            .as_ref()
            .is_some_and(|task| !task.is_finished())
        {
            return Ok(());
        }
        let path = &self.config.socket;
        let folder = path.parent().ok_or(UNAVAILABLE)?;
        let _ = fs::DirBuilder::new().mode(0o700).create(folder);
        if !owned_folder(folder, true) {
            return Err(UNAVAILABLE.into());
        }
        let lock = fs::File::open(folder).map_err(|_| UNAVAILABLE)?;
        lock.try_lock().map_err(|_| UNAVAILABLE)?;
        if let Ok(info) = fs::symlink_metadata(path) {
            use std::os::unix::fs::FileTypeExt as _;
            if !info.file_type().is_socket() {
                return Err(UNAVAILABLE.into());
            }
            fs::remove_file(path).map_err(|_| UNAVAILABLE)?;
        }
        let listener = UnixListener::bind(path).map_err(|_| UNAVAILABLE)?;
        let news = self.news.clone();
        self.listener = Some(tokio::runtime::Handle::current().spawn(async move {
            let _lock = lock;
            let mut tasks = JoinSet::new();
            loop {
                tokio::select! {
                    Some(_) = tasks.join_next(), if !tasks.is_empty()=>{},
                    result=listener.accept()=>{
                        let Ok((stream,_))=result else{break;};
                        if tasks.len()<24{tasks.spawn(serve(stream,news.clone()));}
                    }
                }
            }
        }));
        Ok(())
    }

    fn close(&mut self) {
        if let Some(listener) = self.listener.take() {
            listener.abort();
            let _ = fs::remove_file(&self.config.socket);
        }
    }
}

impl Drop for Hooks {
    fn drop(&mut self) {
        self.close();
        if let Some(job) = self.saving.take() {
            job.abort();
        }
    }
}

pub(in crate::code) struct Call {
    provider: Provider,
    owner: Option<String>,
    session_id: Option<String>,
    folder: PathBuf,
    approval: Approval,
    answer: oneshot::Sender<bool>,
}

impl Call {
    pub(super) fn bind(self, view: &Snapshot, projects: &[String]) -> Option<Pending> {
        if self.answer.is_closed()
            || !view
                .setup
                .iter()
                .any(|s| s.provider == self.provider && s.enabled)
        {
            return None;
        }
        if let Some(session_id) = self.session_id.as_deref() {
            let mut by_session = view.agents.iter().filter(|a| {
                a.can_receive_request()
                    && a.provider == self.provider
                    && projects.contains(&a.project)
                    && a.session_id.as_deref() == Some(session_id)
            });
            if let Some(agent) = by_session.next()
                && by_session.next().is_none()
            {
                return Some(Pending {
                    agent: agent.id.clone(),
                    folder: agent.folder.clone(),
                    provider: agent.provider,
                    approval: self.approval,
                    answer: self.answer,
                });
            }
        }
        let mut matches = view.agents.iter().filter(|a| {
            a.can_receive_request()
                && a.provider == self.provider
                && projects.contains(&a.project)
                && self.owner.as_ref().is_none_or(|id| id == &a.id)
                && Path::new(&a.folder) == self.folder
        });
        let agent = matches.next()?;
        // A shared Codex/Antigravity server may own several terminals. Never guess.
        if matches.next().is_some() {
            return None;
        }
        Some(Pending {
            agent: agent.id.clone(),
            folder: agent.folder.clone(),
            provider: agent.provider,
            approval: self.approval,
            answer: self.answer,
        })
    }
}

fn peer(stream: &UnixStream) -> Option<u32> {
    let creds = stream.peer_cred().ok()?;
    if creds.uid() != Uid::effective().as_raw() {
        return None;
    }
    let pid = u32::try_from(creds.pid()?).ok()?;
    let here = fs::metadata("/proc/self/exe").ok()?;
    let there = fs::metadata(format!("/proc/{pid}/exe")).ok()?;
    (here.ino() == there.ino() && here.dev() == there.dev()).then_some(pid)
}

async fn read_call(stream: &mut UnixStream, answer: oneshot::Sender<bool>) -> Option<Call> {
    let pid = peer(stream)?;
    let kind = usize::from(stream.read_u8().await.ok()?);
    let provider = *KINDS.get(kind)?;
    let count = usize::try_from(stream.read_u32().await.ok()?).ok()?;
    if count > hooks::MAX_INPUT {
        return None;
    }
    let mut bytes = vec![0; count];
    stream.read_exact(&mut bytes).await.ok()?;
    let review = hooks::parse(provider, &bytes)?;
    let mut id = [0_u8; 16];
    getrandom::fill(&mut id).ok()?;
    let id = format!("approval-{:032x}", u128::from_be_bytes(id));
    tokio::task::spawn_blocking(move || {
        let owner = match discovery::terminal_ancestor(pid) {
            Some(agent) if agent.provider == provider => Some(agent.id),
            None if provider == Provider::Codex && discovery::codex_daemon_ancestor(pid) => None,
            None if provider == Provider::Antigravity
                && discovery::antigravity_daemon_ancestor(pid) =>
            {
                None
            }
            _ => return None,
        };
        let folder = fs::canonicalize(review.cwd).ok()?;
        let session_id = (!review.session_id.is_empty()).then_some(review.session_id);
        Some(Call {
            provider,
            owner,
            session_id,
            folder,
            approval: Approval {
                id,
                tool: review.tool,
                detail: review.detail,
            },
            answer,
        })
    })
    .await
    .ok()?
}

async fn serve(mut stream: UnixStream, news: Sender<News>) {
    let (send, receive) = oneshot::channel();
    let Ok(Some(call)) = timeout(Duration::from_secs(3), read_call(&mut stream, send)).await else {
        return;
    };
    let id = call.approval.id.clone();
    if news.try_send(News::Request(call)).is_err() {
        return;
    }
    tokio::select! {
        biased;
        _ = stream.read_u8() => {},
        () = tokio::time::sleep(Duration::from_secs(90)) => {},
        decision = receive => {
            if let Ok(allow) = decision {
                let _ = stream.write_u8(u8::from(allow)).await;
            }
        }
    }
    let _ = news.send(News::Closed(id)).await;
}

/// Entry point for the provider's command hook. No CLI data goes into logs.
pub fn run_terminal_hook(name: &str, path: &Path) {
    let Some(index) = KINDS.iter().position(|p| p.program() == name) else {
        return;
    };
    if !path.is_absolute()
        || !path
            .parent()
            .is_some_and(|parent| owned_folder(parent, true))
    {
        return;
    }
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return;
    };
    let result = runtime.block_on(async {
        timeout(Duration::from_secs(95), async {
            let mut stream = UnixStream::connect(path).await.ok()?;
            peer(&stream)?;
            let mut data = Vec::new();
            tokio::io::stdin()
                .take((hooks::MAX_INPUT + 1) as u64)
                .read_to_end(&mut data)
                .await
                .ok()?;
            if data.len() > hooks::MAX_INPUT {
                return None;
            }
            stream.write_u8(u8::try_from(index).ok()?).await.ok()?;
            stream
                .write_u32(u32::try_from(data.len()).ok()?)
                .await
                .ok()?;
            stream.write_all(&data).await.ok()?;
            let decision = match stream.read_u8().await.ok()? {
                0 => false,
                1 => true,
                _ => return None,
            };
            hooks::reply(KINDS[index], decision)
        })
        .await
    });
    if let Ok(Some(json)) = result {
        let _ = writeln!(io::stdout().lock(), "{json}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::code::terminal_agents::Monitor;
    use sovra_core::code::terminal_agents::Agent;

    fn monitor() -> Monitor {
        let (mut monitor, _) = Monitor::new(None);
        monitor.folders.push("/project".into());
        monitor.current.setup.push(Setup {
            provider: Provider::Codex,
            enabled: true,
        });
        monitor.current.agents.push(Agent {
            id: "first".into(),
            pid: 42,
            provider: Provider::Codex,
            folder: "/project/app".into(),
            project: "/project".into(),
            ..Agent::default()
        });
        monitor
    }

    fn request(owner: Option<&str>) -> (Call, oneshot::Receiver<bool>) {
        let (answer, receiver) = oneshot::channel();
        (
            Call {
                provider: Provider::Codex,
                owner: owner.map(str::to_owned),
                session_id: None,
                folder: "/project/app".into(),
                approval: Approval {
                    id: "once".into(),
                    ..Approval::default()
                },
                answer,
            },
            receiver,
        )
    }

    #[test]
    fn only_the_exact_live_request_can_be_answered_once() {
        let mut monitor = monitor();
        let (call, mut reply) = request(None);
        monitor.accept(call);
        assert!(monitor.snapshot().waiting("first", "once"));
        assert!(monitor.decide("second", "once", true).is_err());
        assert!(monitor.decide("first", "stale", true).is_err());
        assert!(monitor.decide("first", "once", false).is_ok());
        assert!(monitor.decide("first", "once", true).is_err());
        assert_eq!(reply.try_recv(), Ok(false));
        assert!(!monitor.snapshot().waiting("first", "once"));
        assert!(monitor.snapshot().agents[0].connected);
    }

    #[test]
    fn history_and_unattached_threads_cannot_capture_a_real_terminal_request() {
        let mut monitor = monitor();
        let client = monitor.current.agents[0].clone();
        monitor.current.agents = vec![
            Agent {
                id: "saved".into(),
                saved: true,
                ..client.clone()
            },
            Agent {
                id: "thread".into(),
                pid: 0,
                ..client.clone()
            },
        ];
        let (call, _keep) = request(None);
        monitor.accept(call);
        assert_eq!(monitor.pending.len(), 0);
        monitor.current.agents.push(client);
        let (call, _keep) = request(None);
        monitor.accept(call);
        assert!(monitor.snapshot().waiting("first", "once"));
    }

    #[test]
    fn shared_daemon_must_have_one_match_and_direct_calls_must_match_the_owner() {
        let mut monitor = monitor();
        monitor.current.agents.push(Agent {
            id: "second".into(),
            ..monitor.current.agents[0].clone()
        });
        for owner in [None, Some("other")] {
            let (call, _keep) = request(owner);
            monitor.accept(call);
            assert!(monitor.pending.is_empty());
        }
        let (call, _keep) = request(Some("second"));
        monitor.accept(call);
        assert!(monitor.snapshot().waiting("second", "once"));
        monitor.folders.clear();
        assert!(!monitor.snapshot().waiting("second", "once"));
    }

    #[test]
    fn cancelled_disconnected_and_moved_sessions_cannot_grant_permission() {
        let mut monitor = monitor();
        let (call, reply) = request(None);
        monitor.accept(call);
        drop(reply);
        assert!(!monitor.snapshot().waiting("first", "once"));
        let (call, _keep) = request(None);
        monitor.accept(call);
        monitor.current.agents[0].folder = "/elsewhere".into();
        assert!(!monitor.snapshot().waiting("first", "once"));
        monitor.current.agents[0].folder = "/project/app".into();
        monitor.current.setup[0].enabled = false;
        let (call, _keep) = request(None);
        monitor.accept(call);
        assert!(monitor.pending.is_empty());
    }

    #[test]
    fn settings_refuse_symlinks_and_preserve_existing_user_options() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        let other = dir.path().join("other.json");
        fs::write(&other, br#"{"theme":"dark"}"#).unwrap();
        std::os::unix::fs::symlink(&other, &file).unwrap();
        let config = Config {
            registrations: BTreeMap::from([(
                Provider::Claude,
                Registration {
                    file: file.clone(),
                    command: "'/app path/sovra' --terminal-agent-hook claude '/socket'".into(),
                },
            )]),
            socket: dir.path().join("socket"),
        };
        assert!(config.update(Provider::Claude, true).is_err());
        fs::remove_file(&file).unwrap();
        fs::rename(other, &file).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o666)).unwrap();
        assert!(config.update(Provider::Claude, true).is_err());
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        config.update(Provider::Claude, true).unwrap();
        assert!(config.status()[0].enabled);
        config.update(Provider::Claude, false).unwrap();
        assert!(!config.status()[0].enabled);
        let edited: serde_json::Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
        assert_eq!(edited["theme"], "dark");
    }
}
