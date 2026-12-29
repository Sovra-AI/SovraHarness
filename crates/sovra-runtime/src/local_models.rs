//! Owned Ollama processes. Existing services are reused and never stopped by Sovra.

use crate::terminal::{GroupGuard, own_process_group};
use sovra_core::models::{ModelConnection, ModelError, ModelReadiness};
use std::{collections::BTreeMap, path::PathBuf, process::Stdio, time::Duration};
use tokio::{
    process::{Child, Command},
    sync::Mutex,
    time::{Instant, sleep},
};

/// Shares startup across discovery, downloads and concurrent inference requests.
/// Executable locations are supplied by the composition root, never by a model.
#[derive(Debug)]
pub struct LocalModelServers {
    programs: Vec<PathBuf>,
    children: Mutex<BTreeMap<String, Server>>,
    /// One client for every check: building one per model call set up a new
    /// connection pool each time. `None` only if it could not be built.
    client: Option<reqwest::Client>,
    /// Until when each address counts as answering without being asked again.
    /// Every model call checks readiness first; a turn with ten steps would
    /// otherwise ask the server ten times, one caller at a time.
    ready_until: std::sync::Mutex<BTreeMap<String, Instant>>,
    /// What each server last said it made room for, by address and model; `None`
    /// when it is too old to say.
    rooms: std::sync::Mutex<BTreeMap<(String, String), Asked>>,
    /// The room a server started by Sovra makes for each model, unless the person
    /// chose one themselves.
    context: Option<u32>,
}

/// When a server was asked how much room it made, and what it said.
type Asked = (Instant, Option<u64>);

/// A server Sovra started. In a group of its own, so closing the terminal that started
/// Sovra does not end it under an agent that is using it.
#[derive(Debug)]
struct Server {
    child: Child,
    _group: GroupGuard,
}

/// How long an answer from the server is trusted before it is asked again.
const READY_FOR: Duration = Duration::from_secs(10);

/// How long the size a model was loaded with is trusted. Only loading it again
/// changes it, and a server does that when the model was away for minutes.
const ROOM_FOR: Duration = Duration::from_secs(60);

/// How long a server may take to load a model of many gigabytes from a slow disk.
const LOADING: Duration = Duration::from_secs(300);

/// What one check of a local address found.
#[derive(Debug, PartialEq, Eq)]
enum Probe {
    Up,
    /// Nothing is listening there.
    Down,
    /// Something is there but did not answer in time.
    Busy,
}

const NOT_RESPONDING: &str =
    "Ollama is not responding. Check the running server and available memory, then retry.";

impl LocalModelServers {
    pub fn new(ollama_programs: Vec<PathBuf>) -> Self {
        Self {
            programs: ollama_programs,
            children: Mutex::new(BTreeMap::new()),
            client: reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(2))
                .build()
                .ok(),
            ready_until: std::sync::Mutex::new(BTreeMap::new()),
            rooms: std::sync::Mutex::new(BTreeMap::new()),
            context: None,
        }
    }

    /// Servers Sovra starts make room for this many tokens. Left to itself, Ollama
    /// makes room for 4,096 on a graphics card with less than 24 GB, under half of
    /// what Sovra's instructions and tools take before the person has said anything
    /// (<https://docs.ollama.com/context-length>).
    #[must_use]
    pub fn with_context(mut self, tokens: Option<u32>) -> Self {
        self.context = tokens;
        self
    }

    fn recently_ready(&self, address: &str) -> bool {
        self.ready_until
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(address)
            .is_some_and(|until| *until > Instant::now())
    }

    fn mark_ready(&self, address: &str) {
        self.ready_until
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(address.to_owned(), Instant::now() + READY_FOR);
    }

    fn forget_ready(&self, address: &str) {
        self.ready_until
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(address);
    }

    /// Whether a server Sovra started at `address` has exited. `false` when
    /// Sovra started none, or when a start is in progress right now.
    fn owned_server_exited(&self, address: &str) -> bool {
        self.children.try_lock().is_ok_and(|mut children| {
            children
                .get_mut(address)
                .is_some_and(|server| !matches!(server.child.try_wait(), Ok(None)))
        })
    }

    async fn probe(client: &reqwest::Client, address: &str) -> Result<bool, ModelError> {
        match Self::probe_state(client, address).await? {
            Probe::Up => Ok(true),
            Probe::Down => Ok(false),
            Probe::Busy => Err(ModelError(NOT_RESPONDING.into())),
        }
    }

    async fn probe_state(client: &reqwest::Client, address: &str) -> Result<Probe, ModelError> {
        match client
            .get(format!("http://{address}/api/version"))
            .send()
            .await
        {
            Ok(mut response) if response.status().is_success() => {
                let mut body = Vec::new();
                while let Some(chunk) = response
                    .chunk()
                    .await
                    .map_err(|_| ModelError("Could not read Ollama server status.".into()))?
                {
                    if body.len() + chunk.len() > 4096 {
                        return Err(ModelError("The local address did not return an Ollama server status. Check the port.".into()));
                    }
                    body.extend_from_slice(&chunk);
                }
                if serde_json::from_slice::<serde_json::Value>(&body)
                    .ok()
                    .and_then(|value| value["version"].as_str().map(str::to_owned))
                    .is_some()
                {
                    Ok(Probe::Up)
                } else {
                    Err(ModelError(
                        "The local address is not an Ollama server. Check the port.".into(),
                    ))
                }
            }
            Ok(response) => Err(ModelError(format!(
                "The local Ollama address returned HTTP {}. Check its port and authentication settings.",
                response.status().as_u16()
            ))),
            Err(error) if error.is_connect() && !error.is_timeout() => Ok(Probe::Down),
            Err(_) => Ok(Probe::Busy),
        }
    }

    /// The size `model` is loaded with at `address`: `None` when it is not loaded,
    /// `Some(None)` when the server is too old to say.
    async fn room(client: &reqwest::Client, address: &str, model: &str) -> Option<Option<u64>> {
        #[derive(serde::Deserialize)]
        struct Running {
            models: Vec<Loaded>,
        }
        #[derive(serde::Deserialize)]
        struct Loaded {
            model: String,
            context_length: Option<u64>,
        }
        let mut response = client
            .get(format!("http://{address}/api/ps"))
            .send()
            .await
            .ok()?
            .error_for_status()
            .ok()?;
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.ok()? {
            if body.len() + chunk.len() > 256 * 1024 {
                return None;
            }
            body.extend_from_slice(&chunk);
        }
        // A name without a version means its newest one.
        let named = |name: &str| name == model || name.strip_suffix(":latest") == Some(model);
        serde_json::from_slice::<Running>(&body)
            .ok()?
            .models
            .into_iter()
            .find(|loaded| named(&loaded.model))
            .map(|loaded| loaded.context_length.filter(|tokens| *tokens > 0))
    }

    fn launch(&self, address: &str) -> Result<Server, ModelError> {
        for program in &self.programs {
            let mut command = Command::new(program);
            command
                .arg("serve")
                .env("OLLAMA_HOST", address)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .kill_on_drop(true);
            if let Some(tokens) = self.context {
                command.env("OLLAMA_CONTEXT_LENGTH", tokens.to_string());
            }
            own_process_group(&mut command);
            match command.spawn() {
                Ok(child) => {
                    let group = GroupGuard::new(child.id());
                    return Ok(Server { child, _group: group });
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {},
                Err(_) => return Err(ModelError("Could not start Ollama. Check that Ollama is installed and can run on this computer.".into())),
            }
        }
        Err(ModelError("Ollama is not installed or could not be found. Install it from ollama.com, then retry. Sovra will start its server for you.".into()))
    }
}

#[async_trait::async_trait]
impl ModelReadiness for LocalModelServers {
    async fn ensure_ready(&self, connection: &ModelConnection) -> Result<(), ModelError> {
        let Some(address) = sovra_providers::ollama_bind_address(connection) else {
            return Ok(());
        };
        let client = self
            .client
            .as_ref()
            .ok_or_else(|| ModelError("Could not check the local Ollama server.".into()))?;
        // It answered a moment ago. A server Sovra started that has since
        // exited is not trusted: it is started again below.
        if self.recently_ready(&address) && !self.owned_server_exited(&address) {
            return Ok(());
        }
        self.forget_ready(&address);
        // Asked without the gate, so helpers do not queue behind each other's checks.
        match Self::probe_state(client, &address).await? {
            Probe::Up => {
                self.mark_ready(&address);
                return Ok(());
            }
            Probe::Busy => {
                // A server Sovra started that is still running is busy with a
                // model, not broken: let the call through to wait its turn.
                let mut children = self.children.lock().await;
                let alive = children
                    .get_mut(&address)
                    .is_some_and(|server| matches!(server.child.try_wait(), Ok(None)));
                return if alive {
                    Ok(())
                } else {
                    Err(ModelError(NOT_RESPONDING.into()))
                };
            }
            Probe::Down => {}
        }
        // Hold the gate through startup so simultaneous helpers cannot spawn duplicates.
        let mut children = self.children.lock().await;
        // Another helper may have started it while this one waited for the gate.
        if Self::probe(client, &address).await? {
            self.mark_ready(&address);
            return Ok(());
        }
        if let Some(server) = children.get_mut(&address) {
            match server.child.try_wait() {
                Ok(Some(_)) => { children.remove(&address); },
                _ => return Err(ModelError("The Ollama server started by Sovra stopped responding. Retry shortly or restart Sovra.".into())),
            }
        }
        tracing::info!(%address, "starting local Ollama server");
        let mut server = self.launch(&address)?;
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            // A newly bound listener can still be initializing. A short probe
            // timeout must not kill a healthy process before the startup deadline.
            if tokio::time::timeout_at(deadline, Self::probe(client, &address))
                .await
                .is_ok_and(|result| result == Ok(true))
            {
                tracing::info!(%address, "local Ollama server is ready");
                // Another service may have won the bind race; an exited child owns nothing.
                self.mark_ready(&address);
                if server.child.try_wait().ok().flatten().is_none() {
                    children.insert(address, server);
                }
                return Ok(());
            }
            if server
                .child
                .try_wait()
                .map_err(|_| ModelError("Could not check Ollama startup.".into()))?
                .is_some()
            {
                return Err(ModelError("Ollama exited before its server was ready. Check that the port is free and Ollama can start on this computer.".into()));
            }
            if Instant::now() >= deadline {
                return Err(ModelError("Ollama did not start within 30 seconds. Check the installation and available memory, then retry.".into()));
            }
            sleep(Duration::from_millis(200)).await;
        }
    }

    async fn loaded_context(&self, connection: &ModelConnection, model_id: &str) -> Option<u64> {
        let address = sovra_providers::ollama_bind_address(connection)?;
        let client = self.client.as_ref()?;
        let key = (address.clone(), model_id.to_owned());
        let known = self
            .rooms
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&key)
            .copied();
        if let Some((asked, tokens)) = known
            && asked.elapsed() < ROOM_FOR
        {
            return tokens;
        }
        // A server that is down reports it, with what to do, when the call itself runs.
        self.ensure_ready(connection).await.ok()?;
        let mut tokens = Self::room(client, &address, model_id).await;
        if tokens.is_none() {
            // Loading is what the call would wait for anyway. Without a size in the
            // request the server uses the one it uses for the call.
            client
                .post(format!("http://{address}/api/generate"))
                .timeout(LOADING)
                .json(&serde_json::json!({"model": model_id}))
                .send()
                .await
                .ok()?
                .error_for_status()
                .ok()?;
            tokens = Self::room(client, &address, model_id).await;
        }
        let tokens = tokens?;
        self.rooms
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(key, (Instant::now(), tokens));
        tokens
    }
}

#[cfg(test)]
mod tests;

/// Parses `nvidia-smi --query-gpu=name,memory.total --format=csv,noheader,nounits`,
/// returning the GPU with the most VRAM as `(name, bytes)`.
pub(crate) fn parse_nvidia_smi_csv(stdout: &str) -> Option<(String, u64)> {
    stdout
        .lines()
        .filter_map(|line| {
            let (name, mem_mib) = line.rsplit_once(',')?;
            let name = name.trim();
            let mib = mem_mib.trim().parse::<u64>().ok().filter(|n| *n > 0)?;
            (!name.is_empty()).then(|| (name.to_owned(), mib.saturating_mul(1024 * 1024)))
        })
        .max_by_key(|(_, bytes)| *bytes)
}

/// Fills missing discrete GPU name and VRAM via `nvidia-smi` with a short timeout.
/// Silently leaves `info` unchanged when `nvidia-smi` is absent or fails.
pub(crate) async fn enrich_hardware_with_gpu(
    mut info: sovra_core::training::HardwareInfo,
) -> sovra_core::training::HardwareInfo {
    if info.gpu_memory_bytes > 0 {
        return info;
    }
    let output = tokio::time::timeout(
        Duration::from_secs(2),
        Command::new("nvidia-smi")
            .args([
                "--query-gpu=name,memory.total",
                "--format=csv,noheader,nounits",
            ])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output(),
    )
    .await;
    if let Ok(Ok(output)) = output
        && output.status.success()
        && let Ok(stdout) = std::str::from_utf8(&output.stdout)
        && let Some((name, bytes)) = parse_nvidia_smi_csv(stdout)
    {
        info.gpu_memory_bytes = bytes;
        if info.gpus.is_empty() {
            info.gpus.push(name);
        }
        return info.bounded();
    }
    info
}

#[cfg(test)]
mod gpu_tests {
    use super::parse_nvidia_smi_csv;

    #[test]
    fn parses_nvidia_smi_csv_and_picks_largest_gpu() {
        let out = "NVIDIA GeForce GTX 1060, 6144\nNVIDIA GeForce RTX 2080 Ti, 11264\n";
        assert_eq!(
            parse_nvidia_smi_csv(out),
            Some((
                "NVIDIA GeForce RTX 2080 Ti".to_owned(),
                11_264 * 1024 * 1024
            ))
        );
        assert_eq!(parse_nvidia_smi_csv(""), None);
        assert_eq!(parse_nvidia_smi_csv("bad line"), None);
    }
}
