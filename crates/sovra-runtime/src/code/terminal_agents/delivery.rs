//! Explicit delivery to the exact local session selected by the person.
//! Never simulate keystrokes, choose a session by recency or fall back to session/new.
use super::{Connection, Hello, Incoming, Reach, acp, lock, search_path};
use sovra_core::code::terminal_agents::{Agent, Approval, Provider};
use std::{
    path::Path,
    process::Stdio,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};
use tokio::sync::oneshot;

const ONLY_PROVIDER: &str =
    "This helper is open in another app. Reply there to keep its conversation in sync.";
const UNAVAILABLE: &str = "This helper hasn’t shared a session ID. Reply in its own app.";
const NOT_LOADED: &str = "The helper couldn’t reopen this session. Check its sign-in and version in Connections. No message was sent.";
const UNCERTAIN: &str =
    "The helper stopped responding. Check the conversation before sending again.";
const QUEUE: &str = "Queue a follow-up for this Codex session. The command includes your message. Leave out secrets.";
const RESUME: &str = "Continue this saved session in its original folder. Your helper can use its own tools and permissions. Only send if you trust this project.";
static REQUEST: AtomicU64 = AtomicU64::new(1);

pub(in crate::code) fn valid_session_id(provider: Provider, id: &str) -> bool {
    if provider == Provider::OpenCode {
        return id.starts_with("ses_")
            && (5..=128).contains(&id.len())
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'));
    }
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

pub(in crate::code) fn route(agent: &Agent) -> (Option<&'static str>, &'static str) {
    if agent.is_subagent || agent.parent_session_id.is_some() {
        return (
            None,
            "Send instructions from the main session. This helper reports back there.",
        );
    }
    if !agent
        .session_id
        .as_deref()
        .is_some_and(|id| valid_session_id(agent.provider, id))
    {
        return (None, UNAVAILABLE);
    }
    if agent.needs_input() {
        return (
            None,
            "Review the waiting request before sending another message.",
        );
    }
    if agent.provider == Provider::Codex {
        return (Some("Queue message"), QUEUE);
    }
    if !agent.saved {
        return (None, ONLY_PROVIDER);
    }
    if agent.provider == Provider::Gemini {
        return (None, "Resume this conversation in Gemini CLI.");
    }
    (Some("Resume and send"), RESUME)
}

pub(in crate::code) async fn send<F, T>(
    reach: &Reach,
    agent: &Agent,
    text: &str,
    request: F,
) -> Result<String, String>
where
    F: Fn(Approval, oneshot::Sender<bool>) -> T,
    T: Future,
{
    let session = agent.session_id.as_deref().ok_or(UNAVAILABLE)?;
    if route(agent).0.is_none() || !Path::new(&agent.folder).is_absolute() {
        return Err(NOT_LOADED.into());
    }
    let path = search_path(reach.environment.as_ref(), reach.home.as_deref()).await;
    let vars = match &reach.environment {
        Some(e) => e.variables().await,
        None => Vec::new(),
    };
    let engine_id = match agent.provider {
        Provider::Codex => {
            let exe = crate::mcp::resolve_program("codex", path.as_ref());
            if !Path::new(&exe).is_absolute() {
                return Err("Install Codex or check your sign-in in Connections.".into());
            }
            let mut cmd = tokio::process::Command::new(exe);
            cmd.current_dir(&agent.folder)
                .envs(vars)
                .args(["queue", "--thread", session])
                .arg(format!("--message={text}"))
                .arg("--resume")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .kill_on_drop(true);
            crate::terminal::own_process_group(&mut cmd);
            let mut child = cmd
                .spawn()
                .map_err(|_| "Codex couldn’t start. Check Connections.")?;
            let _group = crate::terminal::GroupGuard::new(child.id());
            let mut stderr = child.stderr.take();
            let status = tokio::time::timeout(Duration::from_secs(30), child.wait())
                .await
                .map_err(|_| UNCERTAIN)?
                .map_err(|_| UNCERTAIN)?;
            let mut err_buf = Vec::new();
            if let Some(s) = stderr.take() {
                use tokio::io::AsyncReadExt as _;
                let _ = s.take(4096).read_to_end(&mut err_buf).await;
            }
            if !status.success() {
                return Err("Codex couldn’t confirm the queue. Check the session and that your version supports codex queue.".into());
            }
            let warn = String::from_utf8_lossy(&err_buf).to_ascii_lowercase();
            if warn.contains("warning")
                || warn.contains("could not resume")
                || warn.contains("failed to resume")
            {
                return Ok("Queued in Codex, but automatic resume failed. Open this session in Codex to continue.".into());
            }
            return Ok(
                "Queued in Codex. If it stays idle, open this session in Codex to continue.".into(),
            );
        }
        Provider::Claude => "claude",
        Provider::Grok => "grok",
        Provider::Antigravity => "antigravity",
        Provider::OpenCode => "opencode",
        Provider::Gemini => return Err(NOT_LOADED.into()),
    };
    let engine = sovra_core::code::engine::engine(engine_id).ok_or(NOT_LOADED)?;
    let launch = engine
        .launches
        .iter()
        .find(|l| !super::fetches(l))
        .ok_or(NOT_LOADED)?;
    let program = crate::mcp::resolve_program(launch.program, path.as_ref());
    if !Path::new(&program).is_absolute() {
        return Err(format!(
            "{} is required to continue this session. Check Connections.",
            launch.program
        ));
    }
    let connection = Connection::spawn(
        &program,
        launch.args,
        &agent.folder,
        &vars,
        engine,
        false,
        &reach.spawner,
    )
    .map_err(|_| NOT_LOADED)?;
    resume(
        &connection,
        reach.version,
        session,
        &agent.folder,
        text,
        request,
    )
    .await
}

async fn resume<F, T>(
    connection: &Connection,
    version: &str,
    session: &str,
    folder: &str,
    text: &str,
    request: F,
) -> Result<String, String>
where
    F: Fn(Approval, oneshot::Sender<bool>) -> T,
    T: Future,
{
    let init = connection
        .request(|id| acp::initialize(id, version), Duration::from_secs(45))
        .await
        .map_err(|_| NOT_LOADED)?;
    let hello = Hello::read(&init);
    if !hello.loads_sessions || hello.protocol != acp::PROTOCOL_VERSION {
        return Err(NOT_LOADED.into());
    }
    let loaded = connection
        .request(
            |id| acp::load_session(id, session, folder, &[]),
            Duration::from_secs(60),
        )
        .await
        .map_err(|_| NOT_LOADED)?;
    if loaded
        .get("sessionId")
        .is_some_and(|id| id.as_str() != Some(session))
    {
        return Err(NOT_LOADED.into());
    }
    let (tx, rx) = async_channel::bounded(128);
    *lock(&connection.listener) = Some(tx);
    let (_, mut reply) = connection.ask(|id| acp::prompt(id, session, None, text));
    let limit = tokio::time::sleep(Duration::from_mins(15));
    tokio::pin!(limit);
    loop {
        tokio::select! {
            biased;
            result=&mut reply=>{
                let value=result.map_err(|_|UNCERTAIN)?.map_err(|_|UNCERTAIN)?;
                if let Some(problem)=acp::stop_notice(&value){return Err(problem);}
                return Ok("Message sent. The helper finished its turn.".into());
            }
            ()=&mut limit=>return Err(UNCERTAIN.into()),
            incoming=rx.recv()=>{
                if let Incoming::Request{id,method,params}=incoming.map_err(|_|UNCERTAIN)? {
                    let response=if method=="session/request_permission" && params.get("sessionId").and_then(serde_json::Value::as_str)==Some(session){
                        permission(&id,&params,&request).await
                    } else {acp::unsupported(&id,&method)};
                    connection.send(response);
                }
            }
        }
    }
}

async fn permission<F, T>(id: &serde_json::Value, params: &serde_json::Value, request: &F) -> String
where
    F: Fn(Approval, oneshot::Sender<bool>) -> T,
    T: Future,
{
    // Never turn a one-time answer into an 'always' permission.
    let cancel = || acp::permission_cancelled(id);
    let Some(option) = params["options"]
        .as_array()
        .and_then(|a| a.iter().find(|o| o["kind"] == "allow_once"))
        .and_then(|v| v["optionId"].as_str())
    else {
        return cancel();
    };
    let Some(tool) = params.get("toolCall") else {
        return cancel();
    };
    let Some(name) = tool["title"].as_str() else {
        return cancel();
    };
    let Ok(detail) = serde_json::to_string_pretty(tool) else {
        return cancel();
    };
    if !sovra_core::code::terminal_agents::reviewable(name, &detail) {
        return cancel();
    }
    let (tx, rx) = oneshot::channel();
    let step = Approval {
        id: format!("continue-{}", REQUEST.fetch_add(1, Ordering::Relaxed)),
        tool: name.into(),
        detail,
    };
    let _ = request(step, tx).await;
    if matches!(
        tokio::time::timeout(Duration::from_secs(90), rx).await,
        Ok(Ok(true))
    ) {
        acp::permission_selected(id, option)
    } else {
        cancel()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};

    #[test]
    fn queue_is_for_known_threads_only_and_does_not_address_helpers() {
        let mut agent = Agent {
            provider: Provider::Codex,
            session_id: Some("latest".into()),
            ..Agent::default()
        };
        assert!(route(&agent).0.is_none());
        agent.session_id = Some("00112233-4455-6677-8899-aabbccddeeff".into());
        assert_eq!(route(&agent).0, Some("Queue message"));
        agent.parent_session_id = Some("parent".into());
        assert!(route(&agent).0.is_none());
        agent.parent_session_id = None;
        agent.provider = Provider::Antigravity;
        assert!(route(&agent).0.is_none());
        agent.saved = true;
        assert_eq!(route(&agent).0, Some("Resume and send"));
    }

    #[tokio::test]
    async fn approval_cannot_be_upgraded_to_an_always_rule() {
        let mut params = json!({"toolCall":{"title":"Edit notes","rawInput":{"path":"notes"}},"options":[{"kind":"allow_always","optionId":"forever"}]});
        let allow = |_: Approval, tx: oneshot::Sender<bool>| async move { tx.send(true).unwrap() };
        assert_eq!(
            permission(&json!(4), &params, &allow).await,
            acp::permission_cancelled(&json!(4))
        );
        params["options"][0] = json!({"kind":"allow_once","optionId":"single"});
        assert_eq!(
            permission(&json!(4), &params, &allow).await,
            acp::permission_selected(&json!(4), "single")
        );
        params["toolCall"]["rawInput"] = json!("bearer secret");
        assert_eq!(
            permission(&json!(4), &params, &allow).await,
            acp::permission_cancelled(&json!(4))
        );
    }

    #[tokio::test]
    async fn failed_load_never_sends_or_opens_another_conversation() {
        for success in [true, false] {
            let (stdin, out) = tokio::io::duplex(16384);
            let (mut input, stdout) = tokio::io::duplex(16384);
            let conn = Connection::over(stdin, stdout, &tokio::runtime::Handle::current());
            let mut lines = BufReader::new(out).lines();
            let helper = async {
                for method in ["initialize", "session/load", "session/prompt"] {
                    let request: Value =
                        serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
                    assert_eq!(request["method"], method);
                    let result = if method == "initialize" {
                        json!({"protocolVersion":1,"agentCapabilities":{"loadSession":true}})
                    } else {
                        assert_eq!(request["params"]["sessionId"], "ses_a1");
                        if method == "session/load" {
                            assert_eq!(request["params"]["cwd"], "/orchard");
                            json!({"sessionId": if success {"ses_a1"} else {"ses_wrong"}})
                        } else {
                            assert_eq!(request["params"]["prompt"][0]["text"], "Harvest");
                            json!({"stopReason":"end_turn"})
                        }
                    };
                    let reply = json!({"id":request["id"],"jsonrpc":"2.0","result":result});
                    input
                        .write_all(format!("{reply}\n").as_bytes())
                        .await
                        .unwrap();
                    if method == "session/load" && !success {
                        break;
                    }
                }
            };
            let sending = resume(&conn, "1", "ses_a1", "/orchard", "Harvest", |_, _| async {});
            let ((), result) = tokio::join!(helper, sending);
            assert_eq!(result.is_ok(), success);
        }
    }
}
