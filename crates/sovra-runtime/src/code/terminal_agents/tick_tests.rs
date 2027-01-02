//! What one look for other coding agents costs when nothing changed since the last
//! one. Sovra looks every 5 seconds for as long as it is open.
use super::{
    cli_activity, discovery,
    folders::Folders,
    google_open,
    testing::{self, age, git},
};
use rusqlite::Connection;
use serde_json::json;
use sovra_core::code::{ConfigVariables, terminal_agents::Agent};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};
// Only the measuring test reads processor time, and it is built on Linux alone.
#[cfg(target_os = "linux")]
use std::time::Duration;

/// A made-up home folder with the records of every program Sovra looks for.
struct Home {
    _temp: tempfile::TempDir,
    path: PathBuf,
    projects: Vec<String>,
}

struct Size {
    projects: usize,
    /// Linked worktrees of each project. Without any, a project is no repository.
    trees: usize,
    jobs: usize,
    /// Saved sessions of each program.
    sessions: usize,
}

const SMALL: Size = Size {
    projects: 3,
    trees: 0,
    jobs: 8,
    sessions: 12,
};

fn id(group: u32, n: usize) -> String {
    format!("{group:08x}-1234-5678-9000-{n:012x}")
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

impl Home {
    fn new(size: &Size) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().canonicalize().unwrap();
        let projects = (0..size.projects)
            .map(|n| {
                let folder = path.join(format!("work/project-{n}"));
                fs::create_dir_all(&folder).unwrap();
                if size.trees > 0 {
                    git(&folder, &["init", "--quiet", "--initial-branch=main"]);
                    git(
                        &folder,
                        &["commit", "--quiet", "--allow-empty", "-m", "First"],
                    );
                }
                for tree in 0..size.trees {
                    let copy = path.join(format!("copies/project-{n}-{tree}"));
                    let branch = format!("copy-{tree}");
                    git(
                        &folder,
                        &[
                            "worktree",
                            "add",
                            "--quiet",
                            "-b",
                            &branch,
                            copy.to_str().unwrap(),
                        ],
                    );
                }
                folder.to_str().unwrap().to_owned()
            })
            .collect::<Vec<_>>();
        let home = Self {
            _temp: temp,
            path,
            projects,
        };
        home.save(size);
        home
    }

    /// What every program saved about its sessions.
    fn save(&self, size: &Size) {
        self.claude(size);
        self.grok(size);
        self.codex(size);
        self.antigravity(size);
        self.others(size);
        age(&self.path);
    }

    fn project(&self, n: usize) -> &str {
        &self.projects[n % self.projects.len()]
    }

    fn claude(&self, size: &Size) {
        let base = self.path.join(".claude");
        for n in 0..size.sessions {
            let (id, cwd) = (id(1, n), self.project(n));
            let slug = cwd.replace(|c: char| !c.is_ascii_alphanumeric(), "-");
            let mut lines = vec![
                json!({"type":"user","sessionId":id,"cwd":cwd,"gitBranch":"main"}).to_string(),
                json!({"type":"custom-title","sessionId":id,"customTitle":format!("Task {n}")})
                    .to_string(),
            ];
            lines.extend((0..60).map(|_| {
                json!({"type":"assistant","sessionId":id,"message":"word ".repeat(400)}).to_string()
            }));
            write(
                &base.join("projects").join(slug).join(format!("{id}.jsonl")),
                &(lines.join("\n") + "\n"),
            );
        }
        for n in 0..size.jobs {
            write(
                &self.job(n),
                &job(n, if n % 8 == 0 { "blocked" } else { "done" }),
            );
        }
        write(&base.join("daemon/roster.json"), r#"{"workers":{}}"#);
    }

    fn job(&self, n: usize) -> PathBuf {
        self.path.join(format!(".claude/jobs/{n:08x}/state.json"))
    }

    fn grok(&self, size: &Size) {
        let base = self.path.join(".grok");
        for n in 0..size.sessions {
            let (id, child, cwd) = (id(2, n), id(3, n), self.project(n));
            let folder = base
                .join("sessions")
                .join(cwd.replace('/', "%2F"))
                .join(&id);
            write(
                &folder.join("summary.json"),
                &json!({"info":{"id":id,"cwd":cwd},"generated_title":format!("Grok {n}"),
                    "updated_at":"2026-12-01T10:00:00Z"})
                .to_string(),
            );
            let spawn = json!({"params":{"sessionId":id,"update":{"sessionUpdate":"subagent_spawned",
                "parent_session_id":id,"child_session_id":child}}});
            write(&folder.join("updates.jsonl"), &format!("{spawn}\n"));
            write(
                &folder.join("subagents").join(&child).join("meta.json"),
                &json!({"parent_session_id":id,"child_session_id":child,
                    "description":"Look at the tests","status":"completed"})
                .to_string(),
            );
        }
        write(&base.join("active_sessions.json"), "[]");
    }

    fn codex(&self, size: &Size) {
        let base = self.path.join(".codex");
        fs::create_dir_all(&base).unwrap();
        let mut db = Connection::open(base.join("state_5.sqlite")).unwrap();
        db.execute_batch(
            "CREATE TABLE threads(id TEXT PRIMARY KEY,cwd,name,agent_nickname,updated_at,git_branch,
                archived,originator,title,source,thread_source,attached_thread_parent_id,agent_path);
             CREATE TABLE thread_spawn_edges(parent_thread_id,child_thread_id);",
        )
        .unwrap();
        let all = db.transaction().unwrap();
        for n in 0..size.sessions {
            all.execute(
                "INSERT INTO threads VALUES (?,?,?,NULL,1790000000,'main',0,'codex-tui','','cli',NULL,NULL,NULL)",
                rusqlite::params![id(4, n), self.project(n), format!("Codex {n}")],
            )
            .unwrap();
        }
        all.commit().unwrap();
        let mut db = Connection::open(base.join("thread_history_1.sqlite")).unwrap();
        db.execute_batch(
            "CREATE TABLE thread_turns(thread_id,turn_id,rollout_ordinal,status,
                PRIMARY KEY(thread_id,turn_id));
             CREATE TABLE thread_items(thread_id,turn_id,rollout_ordinal,updated_at_ordinal,item_type,
                PRIMARY KEY(thread_id,turn_id,rollout_ordinal));",
        )
        .unwrap();
        let all = db.transaction().unwrap();
        for n in 0..size.sessions {
            for turn in 0..4 {
                all.execute(
                    "INSERT INTO thread_turns VALUES (?,?,?,'completed')",
                    rusqlite::params![id(4, n), turn, turn],
                )
                .unwrap();
                for item in 0..10 {
                    all.execute(
                        "INSERT INTO thread_items VALUES (?,?,?,?,'agentMessage')",
                        rusqlite::params![id(4, n), turn, item, item],
                    )
                    .unwrap();
                }
            }
        }
        all.commit().unwrap();
    }

    /// Every second conversation belongs to a folder that is no project in Sovra.
    fn antigravity(&self, size: &Size) {
        let base = self.path.join(".gemini/antigravity-cli");
        fs::create_dir_all(&base).unwrap();
        let mut db = Connection::open(base.join("conversation_summaries.db")).unwrap();
        db.execute_batch(
            "CREATE TABLE conversation_summaries(conversation_id TEXT PRIMARY KEY, workspace_uris TEXT,
                title TEXT, step_count INTEGER, last_modified_time TEXT, status TEXT,
                parent_conversation_id TEXT, agent_name TEXT, non_top_level INTEGER,
                not_fully_idle INTEGER, has_waiting_steps INTEGER, killed INTEGER,
                spawner_conversation_id TEXT, nesting_depth INTEGER);",
        )
        .unwrap();
        let all = db.transaction().unwrap();
        for n in 0..size.sessions {
            let folder = if n % 2 == 0 {
                self.project(n).to_owned()
            } else {
                format!("/somewhere/else/{n}")
            };
            all.execute(
                "INSERT INTO conversation_summaries VALUES
                 (?,?,?,5,'2026-12-01 10:00:00','','','',0,0,0,0,'',0)",
                rusqlite::params![
                    id(5, n),
                    format!(r#"["file://{folder}"]"#),
                    format!("Agy {n}")
                ],
            )
            .unwrap();
            write(&self.annotation(n), "last_user_view_time: 1\n");
        }
        all.commit().unwrap();
    }

    fn annotation(&self, n: usize) -> PathBuf {
        self.path
            .join(".gemini/antigravity-cli/annotations")
            .join(format!("{}.pbtxt", id(5, n)))
    }

    fn others(&self, size: &Size) {
        use sha2::{Digest as _, Sha256};
        for n in 0..size.sessions {
            let hash = crate::download::hex(&Sha256::digest(self.project(n).as_bytes()));
            write(
                &self.gemini(n),
                &format!(
                    "{}\n{}\n",
                    json!({"sessionId":id(6, n),"projectHash":hash,"summary":format!("Gemini {n}")}),
                    json!({"type":"user","content":"word ".repeat(400)}),
                ),
            );
        }
        let base = self.path.join(".local/share/opencode");
        fs::create_dir_all(&base).unwrap();
        let mut db = Connection::open(base.join("opencode.db")).unwrap();
        db.execute_batch(
            "CREATE TABLE session(id TEXT PRIMARY KEY, directory TEXT, title TEXT, time_updated INTEGER,
                time_archived INTEGER, summary_files INTEGER, summary_additions INTEGER,
                summary_deletions INTEGER, parent_id TEXT);",
        )
        .unwrap();
        let all = db.transaction().unwrap();
        for n in 0..size.sessions {
            all.execute(
                "INSERT INTO session VALUES (?,?,?,1790000000000,NULL,1,2,3,NULL)",
                rusqlite::params![format!("ses_{n}"), self.project(n), format!("Open {n}")],
            )
            .unwrap();
        }
        all.commit().unwrap();
    }

    fn gemini(&self, n: usize) -> PathBuf {
        self.path.join(format!(
            ".gemini/tmp/project-{}/chats/session-{n}.jsonl",
            n % 8
        ))
    }

    /// The part of a look that reads what the programs saved.
    fn read(&self) -> Vec<Agent> {
        let variables = ConfigVariables::new(BTreeMap::new());
        let projects = Folders::new(self.projects.clone());
        let mut rows = cli_activity::collect(&self.path, &variables, &projects, &mut []);
        rows.extend(google_open::collect(
            &self.path,
            &variables,
            &projects,
            &[],
            &mut [],
        ));
        rows
    }
}

fn job(n: usize, state: &str) -> String {
    let fan = (0..12)
        .map(|item| {
            json!({"id":format!("{item:012x}"),"kind":"agent","label":"Look at the tests",
                "doneAt":1})
        })
        .collect::<Vec<_>>();
    json!({"sessionId":id(1, n),"state":state,"name":format!("Job {n}"),
        "intent":"word ".repeat(800),"fan":fan})
    .to_string()
}

fn find(rows: &[Agent], group: u32, n: usize) -> Option<&Agent> {
    let id = id(group, n);
    rows.iter()
        .find(|row| row.session_id.as_deref() == Some(id.as_str()))
}

#[test]
fn a_look_that_finds_nothing_new_opens_no_file_for_a_saved_session() {
    let home = Home::new(&SMALL);
    let first = home.read();
    // Claude, Grok, Codex, Gemini and OpenCode have 12 each, Antigravity 6.
    assert_eq!(first.len(), 66);
    let opened = testing::files();
    let again = home.read();
    let quiet = testing::files();
    assert_eq!(again, first);
    assert!(opened > 70, "{opened}");
    // The list of Claude's workers and the one of Grok's open sessions, however
    // many sessions, jobs and conversations are saved.
    assert!(
        quiet <= 2,
        "{quiet} files were opened, though none has changed"
    );
}

#[test]
fn a_change_in_any_program_shows_at_the_next_look() {
    let home = Home::new(&SMALL);
    let first = home.read();
    assert_eq!(
        find(&first, 1, 1).unwrap().activity.as_deref(),
        Some("Saved")
    );
    assert_eq!(find(&first, 2, 1).unwrap().title.as_deref(), Some("Grok 1"));

    // A Claude job that now waits for an answer.
    fs::write(home.job(1), job(1, "blocked")).unwrap();
    // A helper of a Grok session that started to work again.
    let (parent, child) = (id(2, 1), id(3, 1));
    let folder = home
        .path
        .join(".grok/sessions")
        .join(home.project(1).replace('/', "%2F"))
        .join(&parent);
    fs::write(
        folder.join("subagents").join(&child).join("meta.json"),
        json!({"parent_session_id":parent,"child_session_id":child,"status":"running"}).to_string(),
    )
    .unwrap();
    // A Codex turn that failed, and a new thread.
    let base = home.path.join(".codex");
    Connection::open(base.join("thread_history_1.sqlite"))
        .unwrap()
        .execute(
            "UPDATE thread_turns SET status='failed' WHERE thread_id=?",
            [id(4, 1)],
        )
        .unwrap();
    Connection::open(base.join("state_5.sqlite"))
        .unwrap()
        .execute(
            "INSERT INTO threads VALUES (?,?,'New',NULL,1790000001,'main',0,'codex-tui','','cli',NULL,NULL,NULL)",
            [id(4, 99), home.project(0).to_owned()],
        )
        .unwrap();
    // An Antigravity conversation that was archived, and one that was renamed.
    fs::write(home.annotation(2), "archived: true\n").unwrap();
    Connection::open(
        home.path
            .join(".gemini/antigravity-cli/conversation_summaries.db"),
    )
    .unwrap()
    .execute(
        "UPDATE conversation_summaries SET title='Renamed' WHERE conversation_id=?",
        [id(5, 4)],
    )
    .unwrap();
    // A Gemini chat that is gone, and an OpenCode session with a new title.
    fs::remove_file(home.gemini(1)).unwrap();
    Connection::open(home.path.join(".local/share/opencode/opencode.db"))
        .unwrap()
        .execute("UPDATE session SET title='Renamed' WHERE id='ses_1'", [])
        .unwrap();

    let rows = home.read();
    let blocked = find(&rows, 1, 1).unwrap();
    assert_eq!(blocked.activity.as_deref(), Some("Waiting for input"));
    let grok = find(&rows, 2, 1).unwrap();
    assert_eq!(grok.summary.as_deref(), Some("Working with helpers"));
    assert_eq!(
        find(&rows, 4, 1).unwrap().activity.as_deref(),
        Some("Failed")
    );
    assert_eq!(find(&rows, 4, 99).unwrap().title.as_deref(), Some("New"));
    assert!(find(&first, 5, 2).is_some() && find(&rows, 5, 2).is_none());
    assert_eq!(find(&rows, 5, 4).unwrap().title.as_deref(), Some("Renamed"));
    assert!(find(&first, 6, 1).is_some() && find(&rows, 6, 1).is_none());
    assert!(
        rows.iter()
            .any(|row| row.session_id.as_deref() == Some("ses_1")
                && row.title.as_deref() == Some("Renamed"))
    );
    // Nothing is held back until a file has been still for a while.
    fs::write(home.job(1), job(1, "done")).unwrap();
    assert_eq!(
        find(&home.read(), 1, 1).unwrap().activity.as_deref(),
        Some("Saved")
    );
}

/// Processor time of this program and of the programs it started and waited for.
#[cfg(target_os = "linux")]
fn processor() -> Duration {
    let stat = fs::read_to_string("/proc/self/stat").unwrap();
    let ticks = stat
        .rsplit(')')
        .next()
        .unwrap()
        .split_whitespace()
        .skip(11)
        .take(4)
        .map(|field| field.parse::<u64>().unwrap())
        .sum::<u64>();
    // Linux counts these in hundredths of a second on every processor Sovra runs on.
    Duration::from_millis(ticks * 10)
}

/// A linked worktree often lies beside the project, and what was done there belongs to it.
#[tokio::test]
async fn saved_sessions_from_a_linked_worktree_are_found_for_every_program() {
    let size = Size {
        projects: 1,
        trees: 1,
        jobs: 0,
        sessions: 0,
    };
    let mut home = Home::new(&size);
    for records in [".claude", ".grok", ".codex", ".gemini", ".local"] {
        fs::remove_dir_all(home.path.join(records)).unwrap();
    }
    let copy = home.path.join("copies/project-0-0");
    let copy = copy.to_str().unwrap().to_owned();
    let project = std::mem::replace(&mut home.projects, vec![copy.clone()]);
    home.save(&Size {
        sessions: 2,
        ..size
    });

    let found = discovery::scan(
        &project,
        None,
        home.path.clone(),
        std::sync::Arc::new(ConfigVariables::new(BTreeMap::new())),
        &discovery::Trees::default(),
        false,
    )
    .await;
    // Claude, Grok, Codex, Antigravity (every second one), Gemini and OpenCode.
    let of = |group| (0..2).filter(|n| find(&found, group, *n).is_some()).count();
    assert_eq!([1, 2, 4, 5, 6].map(of), [2, 2, 2, 1, 2], "{found:#?}");
    assert_eq!(found.len(), 11);
    assert!(found.iter().all(|row| row.folder == copy), "{found:#?}");
}

/// Prints what one look costs in a large home folder. It takes over a minute:
/// `cargo test -p sovra-runtime --lib tick_tests::what_a_look_costs -- --ignored --nocapture`
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "measures; run it by hand"]
async fn what_a_look_costs() {
    let home = Home::new(&Size {
        projects: 100,
        trees: 2,
        jobs: 256,
        sessions: 300,
    });
    let variables = std::sync::Arc::new(ConfigVariables::new(BTreeMap::new()));
    let trees = discovery::Trees::default();
    let claude = home.path.join(".claude");
    let look = || {
        discovery::scan(
            &home.projects,
            Some(&claude),
            home.path.clone(),
            variables.clone(),
            &trees,
            false,
        )
    };
    let found = look().await.len();
    println!(
        "{found} sessions found, Git started {} times",
        testing::git_starts()
    );

    let each = |name: &str, times: u32, work: &mut dyn FnMut()| {
        let start = processor();
        for _ in 0..times {
            work();
        }
        println!("{name}: {:?}", processor().saturating_sub(start) / times);
    };
    let paths = (0..100)
        .flat_map(|n| {
            let copies = home.path.join("copies");
            [
                home.projects[n].clone(),
                copies
                    .join(format!("project-{n}-0"))
                    .to_string_lossy()
                    .into_owned(),
                copies
                    .join(format!("project-{n}-1"))
                    .to_string_lossy()
                    .into_owned(),
            ]
        })
        .collect::<Vec<_>>();
    let paths = Folders::new(paths);
    each("records of Claude, Grok and Codex", 20, &mut || {
        cli_activity::collect(&home.path, &variables, &paths, &mut []);
    });
    testing::files();
    cli_activity::collect(&home.path, &variables, &paths, &mut []);
    println!("  opened {} files", testing::files());
    each("records of the others", 20, &mut || {
        google_open::collect(&home.path, &variables, &paths, &[], &mut []);
    });
    testing::files();
    google_open::collect(&home.path, &variables, &paths, &[], &mut []);
    println!("  opened {} files", testing::files());

    // Twelve looks, 5 seconds apart as in the app: a minute with nothing new.
    let start = processor();
    let mut tick = tokio::time::interval(Duration::from_secs(5));
    for _ in 0..12 {
        tick.tick().await;
        assert_eq!(look().await.len(), found);
    }
    println!(
        "one look, over a minute: {:?}",
        processor().saturating_sub(start) / 12
    );
    println!(
        "Git was started {} times in that minute",
        testing::git_starts()
    );
}
