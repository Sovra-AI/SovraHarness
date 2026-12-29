//! Looking for sessions again when asked, and the person's own names for sessions of
//! other programs, over a pretend home folder with Claude Code's saved sessions.

use super::*;
use sovra_core::code::terminal_agents::{Agent, Name, Search, Snapshot};
use std::{path::PathBuf, sync::Arc};

const FIRST: &str = "11111111-1111-4111-8111-111111111111";
const SECOND: &str = "22222222-2222-4222-8222-222222222222";

struct Home {
    root: tempfile::TempDir,
    project: PathBuf,
}

impl Home {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().canonicalize().unwrap().join("garden");
        std::fs::create_dir_all(&project).unwrap();
        Self { root, project }
    }

    /// A session Claude Code saved for the project.
    fn save(&self, id: &str, title: &str) {
        let folder = self.project.to_str().unwrap();
        let saved = self
            .root
            .path()
            .join("home/.claude/projects")
            .join(folder.replace(|c: char| !c.is_ascii_alphanumeric(), "-"));
        std::fs::create_dir_all(&saved).unwrap();
        let lines = [
            serde_json::json!({
                "type": "user", "sessionId": id, "cwd": folder,
                "message": {"role": "user", "content": "Hello"},
            }),
            serde_json::json!({
                "type": "custom-title", "sessionId": id, "customTitle": title,
            }),
        ]
        .map(|line| line.to_string())
        .join("\n");
        std::fs::write(saved.join(format!("{id}.jsonl")), lines).unwrap();
    }

    fn open(&self) -> crate::Client {
        crate::start_with_services(
            "names-test",
            AgentConfig::default(),
            crate::RuntimeServices {
                code: Some(CodeConfig {
                    directory: self.root.path().join("code"),
                    files: Some(Arc::new(super::super::turn::tests::Memory::default())),
                    global_instructions: Vec::new(),
                    global_commands: None,
                    global_config: None,
                    variables: Arc::default(),
                    projects: Some(self.root.path().join("projects")),
                    skill_files: None,
                    home: Some(self.root.path().join("home")),
                    skill_library: None,
                    agent_files: None,
                }),
                ..crate::RuntimeServices::default()
            },
        )
        .unwrap()
    }
}

/// The next view of other programs' sessions that `want` accepts.
async fn terminals(client: &crate::Client, want: impl Fn(&Snapshot) -> bool) -> Arc<Snapshot> {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            match client.events().recv().await.unwrap() {
                Event::Code(CodeEvent::TerminalAgents(view)) if want(&view) => return view,
                Event::Code(CodeEvent::Error(problem)) => panic!("{problem}"),
                _ => {}
            }
        }
    })
    .await
    .expect("the sessions arrive")
}

fn named<'a>(view: &'a Snapshot, id: &str) -> Option<&'a Agent> {
    view.agents
        .iter()
        .find(|agent| agent.session_id.as_deref() == Some(id))
}

fn done(view: &Snapshot) -> Option<(usize, usize)> {
    match view.search {
        Search::Done { found, new } => Some((found, new)),
        Search::Idle | Search::Looking => None,
    }
}

#[tokio::test]
async fn refresh_says_it_is_looking_and_then_what_is_new() {
    let home = Home::new();
    std::fs::create_dir_all(home.root.path().join("home")).unwrap();
    home.save(FIRST, "Garden");
    let client = home.open();
    open(&client, &home.project).await;
    let view = terminals(&client, |view| named(view, FIRST).is_some()).await;
    assert_eq!(view.search, Search::Idle, "nobody asked yet");

    // One more session appears in the other program, then the person asks.
    home.save(SECOND, "Shed");
    send(&client, CodeCommand::RefreshTerminalAgents);
    terminals(&client, |view| view.search == Search::Looking).await;
    let view = terminals(&client, |view| done(view).is_some()).await;
    assert_eq!(done(&view), Some((2, 1)), "two sessions, one of them new");
    assert!(named(&view, SECOND).is_some());

    // Nothing new is an answer too.
    send(&client, CodeCommand::RefreshTerminalAgents);
    terminals(&client, |view| view.search == Search::Looking).await;
    let view = terminals(&client, |view| done(view).is_some()).await;
    assert_eq!(done(&view), Some((2, 0)));
    stop(client).await;
}

#[tokio::test]
async fn a_name_for_another_programs_session_outlives_a_restart() {
    let home = Home::new();
    std::fs::create_dir_all(home.root.path().join("home")).unwrap();
    home.save(FIRST, "Garden");
    let client = home.open();
    open(&client, &home.project).await;
    let view = terminals(&client, |view| named(view, FIRST).is_some()).await;
    let session = named(&view, FIRST).unwrap();
    assert_eq!(session.title.as_deref(), Some("Garden"));
    assert_eq!(session.name, None);
    let name = |words: &str| CodeCommand::NameTerminalSession {
        agent: session.id.clone(),
        name: Name(words.into()),
    };
    send(&client, name("  Watering plan "));
    let view = terminals(&client, |view| {
        named(view, FIRST).is_some_and(|agent| agent.name.is_some())
    })
    .await;
    assert_eq!(
        named(&view, FIRST).unwrap().name.as_deref(),
        Some("Watering plan")
    );
    stop(client).await;

    let client = home.open();
    send(&client, CodeCommand::Load);
    let view = terminals(&client, |view| named(view, FIRST).is_some()).await;
    let session = named(&view, FIRST).unwrap();
    assert_eq!(session.name.as_deref(), Some("Watering plan"));
    // An empty name gives it back the one from its own program.
    send(
        &client,
        CodeCommand::NameTerminalSession {
            agent: session.id.clone(),
            name: Name(String::new()),
        },
    );
    let view = terminals(&client, |view| {
        named(view, FIRST).is_some_and(|agent| agent.name.is_none())
    })
    .await;
    assert_eq!(
        named(&view, FIRST).unwrap().title.as_deref(),
        Some("Garden")
    );
    stop(client).await;
}
