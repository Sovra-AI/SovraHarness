//! Whether a real AI on this computer can build a workflow: from the person's
//! words to a plan, the press of **Build it**, and the draft it leaves.
//!
//! Not part of any gate, because what a model writes is different every time.
//! It needs [Ollama](https://ollama.com) on this computer with the model in
//! it, and it prints a table:
//!
//! ```sh
//! SOVRA_LIVE_MODEL=qwen2.5-coder:7b cargo nextest run -p sovra-runtime \
//!   --test integration workflow_live:: --run-ignored only --no-capture
//! ```
//!
//! `SOVRA_LIVE_TASKS` names tasks, or is `tuned` or `untuned`.
//! `SOVRA_LIVE_ROUNDS` is how many times each is done. `SOVRA_LIVE_KEEP` is a
//! folder that every exchange is written into.
//!
//! `workflow_live::a_whole_building_is_timed` times one chat instead, from a question before
//! the workflow to one after it: what the person waits for in each turn, and for each request
//! how many tokens the model still had and how many it read.
//!
//! `workflow_live::a_real_ai_uses_a_connected_app` does "check my Notion every Monday": the
//! plan, connecting a stand-in for Notion that this test serves, the build, and then "also add
//! it to my Notion page". It needs no account and does not reach Notion.
//!
//! Nothing leaves this computer: every request goes to 127.0.0.1, whatever
//! else is set. The folders it names do not exist, and nothing looks.

#![allow(
    clippy::unwrap_used,
    reason = "integration tests fail loudly by design"
)]

use std::fmt::Write as _;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;
use sovra_core::Event;
use sovra_core::workflow_builder::{AssumptionAnswer, PlanFace, PlanStanding};
use sovra_core::workflow_desk::{DeskCommand, DeskEvent, PersonAt, Proposer};
use sovra_core::workflows::{
    AskKind, Comparison, Definition, DoStep, Edit, FindingKind, Input, Part, Reference,
    SequenceRef, Slot, StartDay, StartTime, Step, Template, Value as Data, WaitFor, When,
};

use crate::workflow_apps_in_chat::{MONDAY, Person, app, notions, tool};
use crate::workflow_chat_tools::Chat;
use crate::workflow_plan_card::Window;

const OLLAMA: &str = "127.0.0.1:11434";
/// A model that does not fit on the graphics card answers in minutes.
pub(crate) const PATIENCE: Duration = Duration::from_mins(40);

/// One thing the model was asked, and what it cost.
#[derive(Debug, Clone, Default)]
pub(crate) struct Exchange {
    asked: Value,
    answered: String,
    tokens_in: u64,
    /// How many of those the model still had from an earlier request.
    tokens_kept: u64,
    tokens_out: u64,
    /// Until the first word or the first of a call. Ollama gives a call whole.
    first: Duration,
    took: Duration,
    /// When it was asked.
    begun: Option<Instant>,
    /// Whether the model said that its reply is over.
    ended: bool,
}

/// Stands between Sovra and Ollama, hands every byte on as it comes, and keeps what was
/// asked and what it cost.
pub(crate) struct Relay {
    address: std::net::SocketAddr,
    kept: Arc<Mutex<Vec<Exchange>>>,
    /// Requests whose answer has not been read to its end.
    open: Arc<AtomicUsize>,
}

/// One request more is open for as long as this is kept.
struct Open(Arc<AtomicUsize>);

impl Open {
    fn one_more(open: &Arc<AtomicUsize>) -> Self {
        open.fetch_add(1, Ordering::SeqCst);
        Self(Arc::clone(open))
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Relay {
    /// It listens until the test's process ends.
    pub(crate) fn start() -> Self {
        Self::with(None)
    }

    /// One whose requests begin with words the AI has never read. Ollama goes on from what
    /// it still has of any earlier prompt, so without them a second round reads next to
    /// nothing, and the numbers say so of a person's first message too.
    pub(crate) fn never_read_before() -> Self {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap();
        Self::with(Some(format!("({})\n", now.as_nanos())))
    }

    fn with(begins: Option<String>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let kept: Arc<Mutex<Vec<Exchange>>> = Arc::default();
        let open: Arc<AtomicUsize> = Arc::default();
        let (keeps, opens) = (Arc::clone(&kept), Arc::clone(&open));
        let begins: Option<Arc<str>> = begins.map(Arc::from);
        std::thread::spawn(move || {
            for socket in listener.incoming().flatten() {
                let kept = Arc::clone(&keeps);
                let one = Open::one_more(&opens);
                let begins = begins.clone();
                std::thread::spawn(move || {
                    let _one = one;
                    // Sovra stopped listening, or Ollama did: the test sees that itself.
                    let _ = hand_on(socket, &kept, begins.as_deref());
                });
            }
        });
        Self {
            address,
            kept,
            open,
        }
    }

    pub(crate) fn url(&self) -> String {
        format!("http://{}", self.address)
    }

    /// What went to and fro. Sovra has its reply a moment before Ollama has said what it
    /// cost, so this waits for that.
    pub(crate) async fn so_far(&self) -> Vec<Exchange> {
        for _ in 0..100 {
            if self.open.load(Ordering::SeqCst) == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        self.kept.lock().unwrap().clone()
    }
}

fn hand_on(
    socket: TcpStream,
    kept: &Mutex<Vec<Exchange>>,
    begins: Option<&str>,
) -> std::io::Result<()> {
    let mut asks = BufReader::new(socket.try_clone()?);
    let mut answers = socket;
    let mut head = String::new();
    while !head.ends_with("\r\n\r\n") {
        if asks.read_line(&mut head)? == 0 {
            return Ok(());
        }
    }
    let length = head
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, length)| length.trim().parse().ok())
        .unwrap_or(0);
    let mut body = vec![0; length];
    asks.read_exact(&mut body)?;
    let mut words = head.split_whitespace();
    let method = words.next().unwrap_or("GET");
    let path = words.next().unwrap_or("/");
    let is_chat = path == "/v1/chat/completions";
    let mut asked: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    if is_chat && asked["stream"] == true {
        asked["stream_options"] = serde_json::json!({ "include_usage": true });
        if let Some(begins) = begins
            && let Some(Value::String(words)) = asked.pointer_mut("/messages/0/content")
        {
            words.insert_str(0, begins);
        }
        body = asked.to_string().into_bytes();
    }
    let begun = Instant::now();
    let mut ollama = TcpStream::connect(OLLAMA)?;
    ollama.set_read_timeout(Some(PATIENCE))?;
    // The older protocol, so the answer ends where the connection does.
    write!(
        ollama,
        "{method} {path} HTTP/1.0\r\nHost: {OLLAMA}\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\n\r\n",
        body.len()
    )?;
    ollama.write_all(&body)?;
    let mut exchange = Exchange {
        asked,
        begun: Some(begun),
        ..Exchange::default()
    };
    let mut lines = BufReader::new(ollama);
    let mut line = Vec::new();
    let mut listens = true;
    while lines.read_until(b'\n', &mut line)? > 0 {
        if is_chat {
            exchange.reads(&String::from_utf8_lossy(&line));
        }
        // Sovra hangs up where the reply ends. What it cost is told after that.
        listens = listens
            && answers
                .write_all(&line)
                .and_then(|()| answers.flush())
                .is_ok();
        if !listens && !exchange.ended {
            break;
        }
        line.clear();
    }
    if is_chat {
        exchange.took = begun.elapsed();
        kept.lock().unwrap().push(exchange);
    }
    Ok(())
}

impl Exchange {
    /// One line of an answer.
    fn reads(&mut self, line: &str) {
        let Ok(piece) = serde_json::from_str::<Value>(line.strip_prefix("data: ").unwrap_or(line))
        else {
            return;
        };
        let usage = &piece["usage"];
        let count = |value: &Value, so_far: u64| value.as_u64().unwrap_or(0).max(so_far);
        self.tokens_in = count(&usage["prompt_tokens"], self.tokens_in);
        self.tokens_out = count(&usage["completion_tokens"], self.tokens_out);
        self.tokens_kept = count(
            &usage["prompt_tokens_details"]["cached_tokens"],
            self.tokens_kept,
        );
        let choice = &piece["choices"][0];
        self.ended |= choice["finish_reason"].is_string();
        let part = if choice["delta"].is_null() {
            &choice["message"]
        } else {
            &choice["delta"]
        };
        let before = self.answered.len();
        self.answered += part["content"].as_str().unwrap_or_default();
        for call in part["tool_calls"].as_array().into_iter().flatten() {
            self.answered += "\n[call] ";
            self.answered += &call["function"].to_string();
        }
        if before == 0 && !self.answered.is_empty() {
            self.first = self.begun.map(|begun| begun.elapsed()).unwrap_or_default();
        }
    }
}

// ---------------------------------------------------------------------------
// The tasks, and what a right workflow for each is
// ---------------------------------------------------------------------------

struct Task {
    name: &'static str,
    /// Whether the guide was changed with an eye on this one.
    tuned: bool,
    /// The workflow that is open beside the chat, in the easy form. The words
    /// are then about it, and nothing is planned.
    beside: Option<&'static str>,
    words: &'static str,
    /// What is wrong with the workflow, or nothing.
    judge: fn(&Definition) -> Result<(), String>,
}

/// Every step in reading order, with what is under an **If** left out.
fn kinds(steps: &[Step]) -> Vec<&str> {
    steps
        .iter()
        .map(|step| match step {
            Step::Do(step) => step.action.as_str(),
            Step::AskMeFirst(_) => "ask",
            Step::If(_) => "if",
            Step::Wait(_) => "wait",
            Step::Stop(_) => "stop",
        })
        .collect()
}

/// `wanted` are the steps, and a **Stop** at the very end is as good as none.
fn steps_are(steps: &[Step], wanted: &[&[&str]]) -> Result<(), String> {
    let mut found = kinds(steps);
    if found.len() == wanted.len() + 1 && found.last() == Some(&"stop") {
        found.pop();
    }
    let right = found.len() == wanted.len()
        && found
            .iter()
            .zip(wanted)
            .all(|(kind, any)| any.contains(kind));
    right
        .then_some(())
        .ok_or_else(|| format!("its steps are {}", found.join(", ")))
}

fn done<'a>(steps: &'a [Step], action: &str) -> Result<&'a DoStep, String> {
    steps
        .iter()
        .find_map(|step| match step {
            Step::Do(step) if step.action.as_str() == action => Some(step),
            _ => None,
        })
        .ok_or_else(|| format!("it has no {action}"))
}

fn is_text(step: &DoStep, input: &str, wanted: &str) -> Result<(), String> {
    match step.inputs.get(input) {
        Some(Input::Value(Data::Text(text))) if text == wanted => Ok(()),
        other => Err(format!("{input} is {other:?}, not {wanted}")),
    }
}

fn no_input(step: &DoStep, input: &str) -> Result<(), String> {
    match step.inputs.get(input) {
        None => Ok(()),
        Some(given) => Err(format!("{input} is {given:?}, and nobody asked for that")),
    }
}

fn uses_in(template: &Template, field: &str) -> bool {
    template
        .0
        .iter()
        .any(|part| matches!(part, Part::From(from) if ends_with(from, field)))
}

fn ends_with(from: &Reference, field: &str) -> bool {
    from.field.last().is_some_and(|last| last == field)
}

/// Whether a step's text holds an earlier result.
fn says(step: &DoStep, input: &str, field: &str) -> Result<(), String> {
    match step.inputs.get(input) {
        Some(Input::Template(template)) if uses_in(template, field) => Ok(()),
        Some(Input::From(from)) if ends_with(from, field) => Ok(()),
        other => Err(format!("{input} is {other:?}, without {field}")),
    }
}

fn by_hand(workflow: &Definition) -> Result<(), String> {
    match workflow.when {
        When::ByHand => Ok(()),
        When::AtATime { cadence } => Err(format!("it starts by itself: {cadence:?}")),
    }
}

fn starts(workflow: &Definition, wanted: StartTime) -> Result<(), String> {
    match workflow.when {
        When::AtATime { cadence } if cadence == wanted => Ok(()),
        other => Err(format!("it starts {other:?}")),
    }
}

/// The **If** of a workflow that has one at its top.
fn looks(steps: &[Step]) -> Result<&sovra_core::workflows::IfStep, String> {
    steps
        .iter()
        .find_map(|step| match step {
            Step::If(step) => Some(step),
            _ => None,
        })
        .ok_or_else(|| "it has no If".to_owned())
}

const TELLS: &[&str] = &["notify.show", "chat.say"];

/// Counts the files in a folder and shows the number.
const COUNTS: &str = r#"{"name": "Count my invoices", "steps": [
    {"do": "files.list", "id": "list", "folder": "/home/sam/invoices"},
    {"do": "notify.show", "id": "tell", "title": "Invoices", "text": "{list.count}"}
]}"#;

/// The **do** steps of `action` with what they are given for `input`.
fn given<'a>(steps: &'a [Step], action: &str, input: &str) -> Vec<Option<&'a str>> {
    steps
        .iter()
        .filter_map(|step| match step {
            Step::Do(step) if step.action.as_str() == action => {
                Some(match step.inputs.get(input) {
                    Some(Input::Value(Data::Text(text))) => Some(text.as_str()),
                    _ => None,
                })
            }
            _ => None,
        })
        .collect()
}

fn tasks() -> Vec<Task> {
    vec![
        Task {
            name: "count",
            tuned: true,
            beside: None,
            words: "Count the files in /home/sam/invoices, ask me whether the number is right, \
                    and then show me a notification with the number.",
            judge: |workflow| {
                let steps = &workflow.steps;
                by_hand(workflow)?;
                let tell = if let Some(look) = steps.get(2)
                    && kinds(steps) == ["files.list", "ask", "if"]
                    && let Step::If(look) = look
                {
                    // The yes may be looked at by an If of its own.
                    done(&look.then, "notify.show")?
                } else {
                    steps_are(steps, &[&["files.list"], &["ask"], &["notify.show"]])?;
                    done(steps, "notify.show")?
                };
                let list = done(steps, "files.list")?;
                is_text(list, "folder", "/home/sam/invoices")?;
                no_input(list, "ending")?;
                let Step::AskMeFirst(ask) = &steps[1] else {
                    return Err("the second step asks nothing".into());
                };
                if ask.answer != AskKind::Approval || !uses_in(&ask.question, "count") {
                    return Err(format!("it asks {ask:?}"));
                }
                says(tell, "text", "count")
            },
        },
        Task {
            name: "daily",
            tuned: true,
            beside: None,
            words: "Every weekday at nine in the morning, count the files in /home/sam/orders \
                    and tell me how many there are.",
            judge: |workflow| {
                let steps = &workflow.steps;
                starts(workflow, StartTime::Weekdays { hour: 9, minute: 0 })?;
                steps_are(steps, &[&["files.list"], TELLS])?;
                let list = done(steps, "files.list")?;
                is_text(list, "folder", "/home/sam/orders")?;
                no_input(list, "ending")?;
                done(steps, "notify.show")
                    .or_else(|_| done(steps, "chat.say"))
                    .and_then(|tell| says(tell, "text", "count"))
            },
        },
        // As a person says it, with nobody told where the folder is. It is a blank then,
        // and never asked for while the workflow runs.
        Task {
            name: "my-folder",
            tuned: true,
            beside: None,
            words: "Every Monday at nine, count the files in my Invoices folder and show me a \
                    notification with the number.",
            judge: |workflow| {
                let steps = &workflow.steps;
                starts(
                    workflow,
                    StartTime::Weekly {
                        weekday: StartDay::Monday,
                        hour: 9,
                        minute: 0,
                    },
                )?;
                steps_are(steps, &[&["files.list"], &["notify.show"]])?;
                match done(steps, "files.list")?.inputs.get("folder") {
                    Some(Input::Blank { .. }) => {}
                    other => return Err(format!("folder is {other:?}, and nobody said where")),
                }
                says(done(steps, "notify.show")?, "text", "count")
            },
        },
        // The example Sovra gives everywhere.
        Task {
            name: "example",
            tuned: true,
            beside: None,
            words: "Every weekday at nine, count the files in my Invoices folder and tell me \
                    how many there are.",
            judge: |workflow| {
                let steps = &workflow.steps;
                starts(workflow, StartTime::Weekdays { hour: 9, minute: 0 })?;
                steps_are(steps, &[&["files.list"], TELLS])?;
                match done(steps, "files.list")?.inputs.get("folder") {
                    Some(Input::Blank { .. }) => {}
                    other => return Err(format!("folder is {other:?}, and nobody said where")),
                }
                done(steps, "notify.show")
                    .or_else(|_| done(steps, "chat.say"))
                    .and_then(|tell| says(tell, "text", "count"))
            },
        },
        Task {
            name: "word",
            tuned: true,
            beside: None,
            words: "Read the file list.txt in /home/sam/shopping. If it contains the word milk, \
                    say so in the chat. Otherwise stop.",
            judge: |workflow| {
                let steps = &workflow.steps;
                by_hand(workflow)?;
                steps_are(steps, &[&["files.read_text"], &["if"]])?;
                let read = done(steps, "files.read_text")?;
                is_text(read, "folder", "/home/sam/shopping")?;
                is_text(read, "file", "list.txt")?;
                let look = looks(steps)?;
                let milk = |text: &str| text.eq_ignore_ascii_case("milk");
                match &look.test {
                    Comparison::Contains {
                        value: Input::Value(Data::Text(text)),
                    } if milk(text) && ends_with(&look.left, "text") => {}
                    other => return Err(format!("it looks at {:?}, {other:?}", look.left)),
                }
                steps_are(&look.then, &[&["chat.say"]])?;
                if look.otherwise.is_empty() {
                    return Ok(());
                }
                steps_are(&look.otherwise, &[&["stop"]])
            },
        },
        Task {
            name: "copy",
            tuned: true,
            beside: None,
            words: "Copy the file report.pdf from /home/sam/work into /home/sam/backup, and then \
                    save a note that says it was copied.",
            judge: |workflow| {
                let steps = &workflow.steps;
                by_hand(workflow)?;
                steps_are(steps, &[&["files.copy"], &["note.save"]])?;
                let copy = done(steps, "files.copy")?;
                is_text(copy, "file", "report.pdf")?;
                is_text(copy, "from", "/home/sam/work")?;
                is_text(copy, "into", "/home/sam/backup")?;
                is_text(copy, "name", "report.pdf")
            },
        },
        Task {
            name: "move",
            tuned: true,
            beside: None,
            words: "Wait 5 minutes. Then ask me first, and move the file old.txt from \
                    /home/sam/desk into /home/sam/archive.",
            judge: |workflow| {
                let steps = &workflow.steps;
                by_hand(workflow)?;
                let moved = if steps_are(steps, &[&["wait"], &["ask"], &["files.move"]]).is_ok() {
                    done(steps, "files.move")?
                } else {
                    // The yes may be looked at by an If of its own.
                    steps_are(steps, &[&["wait"], &["ask"], &["if"]])?;
                    done(&looks(steps)?.then, "files.move")?
                };
                match &steps[0] {
                    Step::Wait(wait) if wait.wait == (WaitFor::Duration { ms: 300_000 }) => {}
                    other => return Err(format!("it waits {other:?}")),
                }
                is_text(moved, "file", "old.txt")?;
                is_text(moved, "from", "/home/sam/desk")?;
                is_text(moved, "into", "/home/sam/archive")?;
                no_input(moved, "replace")
            },
        },
        Task {
            name: "folder",
            tuned: false,
            beside: None,
            words: "Make a folder called 2027 in /home/sam/photos, and tell me in the chat that \
                    it is there.",
            judge: |workflow| {
                let steps = &workflow.steps;
                by_hand(workflow)?;
                steps_are(steps, &[&["files.make_folder"], &["chat.say"]])?;
                let make = done(steps, "files.make_folder")?;
                is_text(make, "folder", "/home/sam/photos")?;
                is_text(make, "name", "2027")
            },
        },
        Task {
            name: "choice",
            tuned: false,
            beside: None,
            words: "Every Monday at 8:30, ask me whether I work at home or in the office, and \
                    save a note with my answer.",
            judge: |workflow| {
                let steps = &workflow.steps;
                starts(
                    workflow,
                    StartTime::Weekly {
                        weekday: StartDay::Monday,
                        hour: 8,
                        minute: 30,
                    },
                )?;
                steps_are(steps, &[&["ask"], &["note.save"]])?;
                match &steps[0] {
                    Step::AskMeFirst(ask) => match &ask.answer {
                        AskKind::Choice { options } if options.len() == 2 => {}
                        other => return Err(format!("its answer is {other:?}")),
                    },
                    other => return Err(format!("it starts with {other:?}")),
                }
                let note = done(steps, "note.save")?;
                says(note, "text", "choice").or_else(|_| says(note, "title", "choice"))
            },
        },
        Task {
            name: "many",
            // What a plan is told about a time nobody named was written after this
            // one had gone wrong.
            tuned: true,
            beside: None,
            words: "Count the PDF files in /home/sam/scans. If there are more than 20, show me a \
                    notification that the folder is getting full. Otherwise do nothing.",
            judge: |workflow| {
                let steps = &workflow.steps;
                by_hand(workflow)?;
                steps_are(steps, &[&["files.list"], &["if"]])?;
                let list = done(steps, "files.list")?;
                is_text(list, "folder", "/home/sam/scans")?;
                match list.inputs.get("ending") {
                    Some(Input::Value(Data::Text(ending)))
                        if ending.trim_start_matches('.').eq_ignore_ascii_case("pdf") => {}
                    other => return Err(format!("ending is {other:?}")),
                }
                let look = looks(steps)?;
                match &look.test {
                    Comparison::IsMoreThan {
                        value: Input::Value(number),
                    } if *number == Data::number(20) && ends_with(&look.left, "count") => {}
                    other => return Err(format!("it looks at {:?}, {other:?}", look.left)),
                }
                steps_are(&look.then, &[&["notify.show"]])?;
                if look.otherwise.is_empty() {
                    return Ok(());
                }
                steps_are(&look.otherwise, &[&["stop"]])
            },
        },
        Task {
            name: "morning",
            tuned: true,
            beside: None,
            words: "Every weekday at nine, count the files in /home/sam/invoices and show me a \
                    notification with the number.",
            judge: |workflow| {
                let steps = &workflow.steps;
                starts(workflow, StartTime::Weekdays { hour: 9, minute: 0 })?;
                steps_are(steps, &[&["files.list"], &["notify.show"]])?;
                is_text(done(steps, "files.list")?, "folder", "/home/sam/invoices")?;
                says(done(steps, "notify.show")?, "text", "count")
            },
        },
        Task {
            name: "receipts",
            tuned: false,
            beside: None,
            words: "List the .txt files in /home/sam/receipts and save a note with how many \
                    there are.",
            judge: |workflow| {
                let steps = &workflow.steps;
                by_hand(workflow)?;
                steps_are(steps, &[&["files.list"], &["note.save"]])?;
                let list = done(steps, "files.list")?;
                is_text(list, "folder", "/home/sam/receipts")?;
                is_text(list, "ending", ".txt")?;
                says(done(steps, "note.save")?, "text", "count")
            },
        },
        Task {
            name: "todo",
            tuned: false,
            beside: None,
            words: "Every day at 7 in the morning, read todo.txt in /home/sam/desk and write what \
                    it says in the chat.",
            judge: |workflow| {
                let steps = &workflow.steps;
                starts(workflow, StartTime::Daily { hour: 7, minute: 0 })?;
                steps_are(steps, &[&["files.read_text"], &["chat.say"]])?;
                let read = done(steps, "files.read_text")?;
                is_text(read, "file", "todo.txt")?;
                is_text(read, "folder", "/home/sam/desk")?;
                says(done(steps, "chat.say")?, "text", "text")
            },
        },
        Task {
            name: "keep",
            tuned: false,
            beside: None,
            words: "Ask me whether to keep a copy of report.docx. When I say yes, copy it from \
                    /home/sam/work into /home/sam/keep and tell me with a notification.",
            judge: |workflow| {
                let steps = &workflow.steps;
                by_hand(workflow)?;
                steps_are(steps, &[&["ask"], &["files.copy"], &["notify.show"]])?;
                let copy = done(steps, "files.copy")?;
                is_text(copy, "file", "report.docx")?;
                is_text(copy, "from", "/home/sam/work")?;
                is_text(copy, "into", "/home/sam/keep")
            },
        },
        Task {
            name: "open-wait",
            tuned: false,
            beside: Some(COUNTS),
            words: "Wait ten minutes before it shows the notification.",
            judge: |workflow| {
                steps_are(
                    &workflow.steps,
                    &[&["files.list"], &["wait"], &["notify.show"]],
                )
            },
        },
        Task {
            name: "open-why",
            tuned: false,
            beside: Some(COUNTS),
            words: "What does it do, and when does it start?",
            judge: |workflow| {
                by_hand(workflow)?;
                steps_are(&workflow.steps, &[&["files.list"], &["notify.show"]])
            },
        },
        Task {
            name: "open-add",
            tuned: true,
            beside: Some(COUNTS),
            words: "In this workflow, also list the files in /home/sam/paid, as a new step before \
                    the notification.",
            judge: |workflow| {
                let steps = &workflow.steps;
                steps_are(steps, &[&["files.list"], &["files.list"], &["notify.show"]])?;
                // "Before the notification" is said, and not which list comes first.
                let mut folders = given(steps, "files.list", "folder");
                folders.sort_unstable();
                if folders != [Some("/home/sam/invoices"), Some("/home/sam/paid")] {
                    return Err(format!("it lists {folders:?}"));
                }
                says(done(steps, "notify.show")?, "text", "count")
            },
        },
        Task {
            name: "open-when",
            tuned: true,
            beside: Some(COUNTS),
            words: "Start it every Monday at ten.",
            judge: |workflow| {
                steps_are(&workflow.steps, &[&["files.list"], &["notify.show"]])?;
                starts(
                    workflow,
                    StartTime::Weekly {
                        weekday: StartDay::Monday,
                        hour: 10,
                        minute: 0,
                    },
                )
            },
        },
        Task {
            name: "open-ask",
            tuned: true,
            beside: Some(COUNTS),
            words: "Ask me if the number is right before it shows the notification.",
            judge: |workflow| {
                let steps = &workflow.steps;
                steps_are(steps, &[&["files.list"], &["ask"], &["notify.show"]])?;
                match &steps[1] {
                    Step::AskMeFirst(ask) if ask.answer == AskKind::Approval => Ok(()),
                    other => Err(format!("it asks {other:?}")),
                }
            },
        },
        Task {
            name: "open-out",
            tuned: false,
            beside: Some(COUNTS),
            words: "I do not need the notification any more, so take it out.",
            judge: |workflow| {
                let steps = &workflow.steps;
                steps_are(steps, &[&["files.list"]])?;
                is_text(done(steps, "files.list")?, "folder", "/home/sam/invoices")
            },
        },
        Task {
            name: "open-note",
            tuned: false,
            beside: Some(COUNTS),
            words: "After the notification, save the number in a note called Invoices as well.",
            judge: |workflow| {
                let steps = &workflow.steps;
                steps_are(steps, &[&["files.list"], &["notify.show"], &["note.save"]])?;
                says(done(steps, "note.save")?, "text", "count")
            },
        },
        Task {
            name: "open-text",
            tuned: false,
            beside: Some(COUNTS),
            words: "Take the notification out of this workflow and write the number in the chat \
                    instead.",
            judge: |workflow| {
                let steps = &workflow.steps;
                steps_are(steps, &[&["files.list"], &["chat.say"]])?;
                is_text(done(steps, "files.list")?, "folder", "/home/sam/invoices")?;
                says(done(steps, "chat.say")?, "text", "count")
            },
        },
    ]
}

// ---------------------------------------------------------------------------
// One task, from the words to the draft
// ---------------------------------------------------------------------------

/// One line of the table.
struct Row {
    task: &'static str,
    tuned: bool,
    /// Whether there was a plan, when there should be one.
    planned: &'static str,
    /// Whether the reply that builds came to its end, and what is wrong with
    /// what it left.
    came: Result<(), String>,
    calls: usize,
    refusals: usize,
    /// What went to and fro for the plan, and after the press.
    planning: Vec<Exchange>,
    asked: Vec<Exchange>,
}

/// What the tools answered since the person's last message.
fn answers_in(exchanges: &[Exchange]) -> Vec<Value> {
    let Some(messages) = exchanges
        .last()
        .and_then(|last| last.asked["messages"].as_array())
    else {
        return Vec::new();
    };
    let from = messages
        .iter()
        .rposition(|message| message["role"] == "user")
        .unwrap_or(0);
    messages[from..]
        .iter()
        .filter(|message| message["role"] == "tool")
        .map(|message| match &message["content"] {
            Value::String(text) => serde_json::from_str(text).unwrap_or(Value::Null),
            other => other.clone(),
        })
        .collect()
}

/// What the person who runs this set for it.
#[expect(
    clippy::disallowed_methods,
    reason = "run by hand, and told what to do as its description says"
)]
pub(crate) fn set(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

/// What a request cost, in tokens: how many calls, how many the AI was sent, how many of
/// them it had to read because it had not read them before, and how many it wrote. None of
/// it depends on how busy the computer is.
pub(crate) fn cost(exchanges: &[Exchange]) -> [u64; 4] {
    exchanges
        .iter()
        .fold([0; 4], |[calls, sent, read, wrote], one| {
            let anew = one.tokens_in.saturating_sub(one.tokens_kept);
            [
                calls + 1,
                sent + one.tokens_in,
                read + anew,
                wrote + one.tokens_out,
            ]
        })
}

/// Every exchange as text: the whole of what was asked where the person did
/// something, and otherwise the last answer of a tool.
pub(crate) fn written(exchanges: &[Exchange], before: usize) -> String {
    let mut text = String::new();
    for (at, exchange) in exchanges.iter().enumerate() {
        let messages = exchange.asked["messages"].as_array().unwrap();
        if at == 0 || at == before {
            let _ = writeln!(text, "######## asked {at}");
            for message in messages {
                let role = message["role"].as_str().unwrap_or_default();
                let said = match &message["content"] {
                    Value::String(words) => words.clone(),
                    other => other.to_string(),
                };
                let _ = writeln!(text, "---- {role}\n{said}");
            }
            let _ = writeln!(text, "---- tools\n{}", exchange.asked["tools"]);
        } else if let Some(last) = messages.last() {
            let _ = writeln!(text, "######## told {at}\n{}", last["content"]);
        }
        let _ = writeln!(
            text,
            "======== answered {at} ({} in, {} of them kept, {} out, {:.1} s)\n{}",
            exchange.tokens_in,
            exchange.tokens_kept,
            exchange.tokens_out,
            exchange.took.as_secs_f64(),
            exchange.answered
        );
    }
    text
}

async fn does(task: &Task, model: &str, round: u128) -> Row {
    let relay = Relay::start();
    let chat = Chat::start_with_a_real_ai(model, PATIENCE, relay.url()).await;
    let mut window = Window::new(900 + round);
    let mut before = 0;
    let (planned, came, made) = if let Some(open) = task.beside {
        let id = chat.persons(open).await;
        window.state.workflow_beside = Some((window.session(), id.clone()));
        let came = window.says_to_a_real_ai(&chat, task.words).await;
        ("-", came, Some(chat.open(&id).await))
    } else {
        let mut came = window
            .says_to_a_real_ai(&chat, &format!("/workflows {}", task.words))
            .await;
        if came.is_ok() && window.cards().is_empty() {
            // It asked something. Everything is in the words already.
            came = window
                .says_to_a_real_ai(
                    &chat,
                    "Everything is in my first message. Please show me the plan.",
                )
                .await;
        }
        before = relay.so_far().await.len();
        let planned = window.cards().pop();
        if let Some(card) = &planned {
            let answers = vec![AssumptionAnswer::AsItWas; card.assumptions.len()];
            came = window.builds_with_a_real_ai(&chat, answers).await;
        }
        let made = match window.faces().pop() {
            Some(PlanFace::Built { workflow, .. } | PlanFace::StoppedShort { workflow, .. }) => {
                Some(chat.open(&workflow).await)
            }
            _ => None,
        };
        (if planned.is_some() { "yes" } else { "no" }, came, made)
    };
    let mut planning = relay.so_far().await;
    let asked = planning.split_off(before);
    let told = answers_in(&asked);
    let came = came.and_then(|()| match (planned, &made) {
        ("no", _) => Err("there was no plan".to_owned()),
        (_, None) => Err("no workflow was made".to_owned()),
        (_, Some(view)) => {
            (task.judge)(&view.definition)?;
            // A blank is the person's to fill in, and each task says whether one is right.
            let mut errors = view.report.errors();
            match errors.find(|finding| finding.kind != FindingKind::Blank) {
                None => Ok(()),
                Some(finding) => Err(finding.message.clone()),
            }
        }
    });
    if let Some(folder) = set("SOVRA_LIVE_KEEP") {
        let mut text = written(&relay.so_far().await, before);
        if let Some(view) = &made {
            let _ = writeln!(text, "######## made\n{}", view.definition.canonical_json());
        }
        let _ = writeln!(text, "######## {came:?}");
        let name = format!("{}-{round}.txt", task.name);
        std::fs::write(std::path::Path::new(&folder).join(name), text).unwrap();
    }
    chat.stop().await;
    Row {
        task: task.name,
        tuned: task.tuned,
        planned,
        came,
        calls: told.len(),
        refusals: told
            .iter()
            .filter(|answer| answer["result"] == "refused")
            .count(),
        planning,
        asked,
    }
}

pub(crate) fn line(text: &str) {
    let mut out = std::io::stdout().lock();
    writeln!(out, "{text}").unwrap();
    out.flush().unwrap();
}

#[tokio::test]
#[ignore = "asks a real AI on this computer, which takes minutes and answers differently each time"]
async fn a_real_ai_plans_and_builds() {
    let model = set("SOVRA_LIVE_MODEL").unwrap_or_else(|| "qwen2.5-coder:7b".to_owned());
    let which = set("SOVRA_LIVE_TASKS").unwrap_or_else(|| "tuned".to_owned());
    let rounds: u128 = set("SOVRA_LIVE_ROUNDS")
        .and_then(|rounds| rounds.parse().ok())
        .unwrap_or(1);
    line(&format!(
        "\n{model}. The plan is from the message to the card. The rest is from the press of \
         Build it, or from the words about an open workflow:\n"
    ));
    line(
        "| Task | Round | Plan | Plan, seconds | Right | Tool calls | Refusals | Tokens in | Tokens out | Seconds | All, seconds | What is wrong |",
    );
    line("| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |");
    let mut rows = Vec::new();
    for task in tasks() {
        let wanted = match which.as_str() {
            "all" => true,
            "tuned" => task.tuned,
            "untuned" => !task.tuned,
            names => names.split(',').any(|name| name.trim() == task.name),
        };
        if !wanted {
            continue;
        }
        for round in 1..=rounds {
            let row = does(&task, &model, round).await;
            let sum = |count: fn(&Exchange) -> u64| row.asked.iter().map(count).sum::<u64>();
            let seconds = |of: &[Exchange]| {
                of.iter()
                    .map(|asked| asked.took)
                    .sum::<Duration>()
                    .as_secs_f64()
            };
            let (plan, build) = (seconds(&row.planning), seconds(&row.asked));
            line(&format!(
                "| {} | {round} | {} | {plan:.0} | {} | {} | {} | {} | {} | {build:.0} | {:.0} | {} |",
                row.task,
                row.planned,
                if row.came.is_ok() { "yes" } else { "no" },
                row.calls,
                row.refusals,
                sum(|asked| asked.tokens_in),
                sum(|asked| asked.tokens_out),
                plan + build,
                row.came.as_ref().err().map_or("", String::as_str)
            ));
            rows.push(row);
        }
    }
    for (tuned, name) in [(true, "tuned on"), (false, "not tuned on")] {
        let these: Vec<&Row> = rows.iter().filter(|row| row.tuned == tuned).collect();
        if !these.is_empty() {
            let right = these.iter().filter(|row| row.came.is_ok()).count();
            line(&format!(
                "\n{right} of {} right, of those {name}.",
                these.len()
            ));
        }
    }
}

// ---------------------------------------------------------------------------
// One whole building, message by message
// ---------------------------------------------------------------------------

/// What the person does next in the building that is timed.
enum Does {
    Says(&'static str),
    /// The same with the workflow open beside the chat, and the mark on.
    SaysAboutIt(&'static str),
    BuildsIt,
}

const WHOLE_BUILDING: &[(&str, Does)] = &[
    (
        "a question first",
        Does::Says("In one short sentence, what is an invoice?"),
    ),
    (
        "ask for it",
        Does::Says(
            "/workflows Count the files in /home/sam/invoices, ask me whether the number is \
             right, and then show me a notification with the number.",
        ),
    ),
    ("Build it", Does::BuildsIt),
    ("when", Does::SaysAboutIt("Start it every Monday at ten.")),
    (
        "one more step",
        Does::SaysAboutIt("At the end, save the number in a note called Invoices as well."),
    ),
    (
        "a question between",
        Does::Says("In one short sentence, what is a receipt?"),
    ),
    (
        "take it out",
        Does::SaysAboutIt("I do not need the note any more, so take it out."),
    ),
    (
        "a question after",
        Does::Says("In one short sentence, what is a budget?"),
    ),
];

/// What the person waits for in a turn, from when they pressed the key.
#[derive(Default)]
struct Waits {
    word: Option<Duration>,
    /// The plan's card, or the first change of a workflow.
    thing: Option<Duration>,
    over: Duration,
}

impl Waits {
    fn sees(&mut self, event: &Event, at: Duration) {
        match event {
            Event::AgentChunk { text, .. } if !text.trim().is_empty() => {
                self.word.get_or_insert(at);
            }
            Event::WorkflowPlan(told) if told.standing == PlanStanding::Waiting => {
                self.thing.get_or_insert(at);
            }
            Event::WorkflowDesk(DeskEvent::Changed { .. }) => {
                self.thing.get_or_insert(at);
            }
            _ => {}
        }
    }
}

/// Times one chat from a question before the workflow to one after it, and prints what
/// each request to the AI cost.
#[tokio::test]
#[ignore = "asks a real AI on this computer, which takes minutes and answers differently each time"]
async fn a_whole_building_is_timed() {
    let model = set("SOVRA_LIVE_MODEL").unwrap_or_else(|| "qwen2.5-coder:7b".to_owned());
    let relay = Relay::start();
    let chat = Chat::start_with_a_real_ai(&model, PATIENCE, relay.url()).await;
    let mut window = Window::new(990);
    let mut made = None;
    line(&format!(
        "\n{model}, seconds from the person's key to what they see:\n\n\
         | The person | First word | Card or change | Over | Requests | Tokens in | Kept | Read | Out |\n\
         | --- | --- | --- | --- | --- | --- | --- | --- | --- |"
    ));
    let mut turns = Vec::new();
    for (name, does) in WHOLE_BUILDING {
        let before = relay.so_far().await.len();
        let begun = Instant::now();
        let mut waits = Waits::default();
        let mut sees = |event: &Event| waits.sees(event, begun.elapsed());
        window.state.workflow_beside = None;
        let came = match does {
            Does::Says(words) => window.watched(&chat, words, &mut sees).await,
            Does::SaysAboutIt(words) => {
                let Some(id) = made.clone() else { continue };
                window.state.workflow_beside = Some((window.session(), id));
                window.watched(&chat, words, &mut sees).await
            }
            Does::BuildsIt => {
                let Some(card) = window.cards().pop() else {
                    continue;
                };
                let answers = vec![AssumptionAnswer::AsItWas; card.assumptions.len()];
                let came = window.watched_building(&chat, answers, &mut sees).await;
                if let Some(
                    PlanFace::Built { workflow, .. } | PlanFace::StoppedShort { workflow, .. },
                ) = window.faces().pop()
                {
                    made = Some(workflow);
                }
                came
            }
        };
        waits.over = begun.elapsed();
        let asked = relay.so_far().await.split_off(before);
        let sum = |count: fn(&Exchange) -> u64| asked.iter().map(count).sum::<u64>();
        let shown = |at: Option<Duration>| {
            at.map_or("-".to_owned(), |at| format!("{:.1}", at.as_secs_f64()))
        };
        let (tokens, kept) = (sum(|asked| asked.tokens_in), sum(|asked| asked.tokens_kept));
        line(&format!(
            "| {name}{} | {} | {} | {:.1} | {} | {tokens} | {kept} | {} | {} |",
            came.err().map_or(String::new(), |why| format!(" ({why})")),
            shown(waits.word),
            shown(waits.thing),
            waits.over.as_secs_f64(),
            asked.len(),
            tokens.saturating_sub(kept),
            sum(|asked| asked.tokens_out),
        ));
        turns.push((*name, asked));
    }
    line("\n| Turn | Request | Tokens in | Kept | Read | Out | First piece, s | All, s |");
    line("| --- | --- | --- | --- | --- | --- | --- | --- |");
    let mut kept = Vec::new();
    for (name, asked) in &turns {
        for (at, asked) in asked.iter().enumerate() {
            line(&format!(
                "| {name} | {} | {} | {} | {} | {} | {:.2} | {:.2} |",
                at + 1,
                asked.tokens_in,
                asked.tokens_kept,
                asked.tokens_in.saturating_sub(asked.tokens_kept),
                asked.tokens_out,
                asked.first.as_secs_f64(),
                asked.took.as_secs_f64(),
            ));
            kept.push(serde_json::json!({
                "turn": name, "asked": asked.asked, "answered": asked.answered,
                "in": asked.tokens_in, "kept": asked.tokens_kept, "out": asked.tokens_out,
                "first": asked.first.as_secs_f64(), "took": asked.took.as_secs_f64(),
            }));
        }
    }
    if let Some(id) = made {
        let view = chat.open(&id).await;
        line(&format!("\n{}", view.definition.canonical_json()));
    }
    if let Some(folder) = set("SOVRA_LIVE_KEEP") {
        let path = std::path::Path::new(&folder).join("whole-building.json");
        std::fs::write(path, Value::from(kept).to_string()).unwrap();
    }
    chat.stop().await;
}

/// Whether a step that the person wants gone goes, and the others stay. The chat has
/// spoken of the steps before, which is when a small AI puts one back. And what the
/// person has undone is not done again with their next wish.
#[tokio::test]
#[ignore = "asks a real AI on this computer, which takes minutes and answers differently each time"]
async fn a_step_the_person_wants_gone_goes() {
    // What the person writes, the steps that are there then, and whether they undo it.
    const WISHES: [(&str, &[&str], bool); 5] = [
        ("Take the notification out.", &["list", "sure"], true),
        (
            "Start it every Monday at ten.",
            &["list", "sure", "tell"],
            false,
        ),
        ("Take the notification out.", &["list", "sure"], false),
        ("I do not want the question any more.", &["list"], false),
        ("Remove the last step.", &[], false),
    ];
    let model = set("SOVRA_LIVE_MODEL").unwrap_or_else(|| "qwen2.5-coder:7b".to_owned());
    let rounds: u128 = set("SOVRA_LIVE_ROUNDS")
        .and_then(|rounds| rounds.parse().ok())
        .unwrap_or(1);
    let relay = Relay::start();
    let chat = Chat::start_with_a_real_ai(&model, PATIENCE, relay.url()).await;
    let steps = serde_json::json!({ "name": "Invoice count", "steps": [
        { "do": "files.list", "id": "list", "folder": crate::workflow_chat_tools::folder("Invoices") },
        { "ask": "There are {list.count} invoices. Is that right?", "id": "sure" },
        { "do": "notify.show", "id": "tell", "title": "Invoices counted",
          "text": "You have {list.count} invoices." },
    ] });
    let (mut went, mut offered) = (0, 0);
    for round in 0..rounds {
        let mut window = Window::new(700 + round);
        let id = chat.persons(&steps.to_string()).await;
        let start = chat.open(&id).await.definition.steps;
        window.state.workflow_beside = Some((window.session(), id.clone()));
        let before = relay.so_far().await.len();
        window
            .watched(&chat, "Is it on, and what does it do?", &mut |_| {})
            .await
            .unwrap();
        for one in relay.so_far().await.split_off(before) {
            let said = one.answered.clone();
            line(&format!("\nround {round}: Is it on? -> {said}"));
            let said = said.to_lowercase();
            offered += u32::from(
                [
                    "i can turn",
                    "i can switch",
                    "me to turn",
                    "me to switch",
                    "me to activate",
                ]
                .iter()
                .any(|offer| said.contains(offer)),
            );
        }
        for (wish, wanted, undoes) in WISHES {
            let before = relay.so_far().await.len();
            let _ = window.watched(&chat, wish, &mut |_| {}).await;
            let asked = relay.so_far().await.split_off(before);
            let now = chat.open(&id).await;
            let left: Vec<&str> = now
                .definition
                .steps
                .iter()
                .map(|step| step.id().as_str())
                .collect();
            let right = left == wanted;
            went += u32::from(right);
            line(&format!(
                "\nround {round}: {wish} -> {left:?}{}",
                if right { "" } else { "  NOT AS ASKED" }
            ));
            if !right {
                for one in &asked {
                    line(&format!("  AI: {}", one.answered));
                }
                line(&format!("  Sovra: {:?}", answers_in(&asked)));
                // The person puts it right by hand, so that the next wish is judged alone.
                let out = now
                    .definition
                    .steps
                    .iter()
                    .rev()
                    .map(|step| Edit::RemoveStep {
                        step: step.id().clone(),
                    });
                let right = start
                    .iter()
                    .filter(|step| wanted.contains(&step.id().as_str()));
                let edits = out.chain(right.enumerate().map(|(at, step)| Edit::AddStep {
                    at: Slot::new(SequenceRef::Top, at),
                    step: step.clone(),
                }));
                let by_hand = DeskCommand::ApplyEdits {
                    id: id.clone(),
                    edits: edits.collect(),
                    by: Proposer::Person,
                    from: PersonAt::ThisComputer,
                };
                let put_right = chat.desk(by_hand).await;
                assert!(
                    matches!(put_right, DeskEvent::Changed { .. }),
                    "{put_right:?}"
                );
            }
            if undoes {
                let back = chat.desk(DeskCommand::Undo { id: id.clone() }).await;
                assert!(matches!(back, DeskEvent::Changed { .. }), "{back:?}");
            }
        }
    }
    line(&format!(
        "\n{went} of {} as asked, and it offered {offered} times to switch the workflow on",
        5 * rounds
    ));
    chat.stop().await;
}

/// A stand-in with the tools Notion has, as far as they matter here, and words as long.
fn notion_like() -> crate::http::Server {
    let long = " Use it when it helps, and read all of this first.".repeat(40);
    let mut tools = notions();
    for (name, says, needs, looks) in [
        ("notion-fetch", "Read one page by its ID.", "id", true),
        ("notion-get-users", "Find members.", "query", true),
        ("notion-get-comments", "Read comments.", "page_id", true),
        ("notion-create-pages", "Create pages.", "pages", false),
        ("notion-move-pages", "Move pages.", "page_ids", false),
        ("notion-duplicate-page", "Copy a page.", "page_id", false),
        ("notion-create-comment", "Comment.", "page_id", false),
    ] {
        tools.push(tool(name, &format!("{says}{long}"), needs, looks));
    }
    app(tools)
}

/// What is wrong with the Monday workflow, if anything is.
fn checks_notion_on_mondays(workflow: &Definition, service: &str) -> Result<(), String> {
    use sovra_core::workflows::StartDay;
    match &workflow.when {
        When::AtATime {
            cadence:
                StartTime::Weekly {
                    weekday: StartDay::Monday,
                    ..
                },
        } => {}
        other => return Err(format!("it starts {other:?}")),
    }
    let used: Vec<String> = workflow.actions().iter().map(ToString::to_string).collect();
    let of_the_app = format!("connected.{service}.");
    if !used.iter().any(|action| action.starts_with(&of_the_app)) {
        return Err(format!("it does not look in Notion: {used:?}"));
    }
    let tells = workflow.outline().iter().any(|row| match row.step {
        Step::Do(step) => {
            ["notify.show", "chat.say"].contains(&step.action.as_str())
                && says(step, "text", "answer").is_ok()
        }
        Step::AskMeFirst(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_) => false,
    });
    if tells {
        Ok(())
    } else {
        Err(format!("it does not tell what it found: {used:?}"))
    }
}

/// The whole journey with an app: what a small AI makes of it, round after round.
#[tokio::test]
#[ignore = "asks a real AI on this computer, which takes minutes and answers differently each time"]
async fn a_real_ai_uses_a_connected_app() {
    let model = set("SOVRA_LIVE_MODEL").unwrap_or_else(|| "qwen2.5-coder:7b".to_owned());
    let rounds: u128 = set("SOVRA_LIVE_ROUNDS")
        .and_then(|rounds| rounds.parse().ok())
        .unwrap_or(1);
    let (mut built, mut added) = (0, 0);
    for round in 0..rounds {
        let relay = Relay::start();
        let chat = Chat::start_with_a_real_ai(&model, PATIENCE, relay.url()).await;
        let notion = notion_like();
        let mut person = Person::in_a(chat, 800 + round);
        let mut plain = person
            .window
            .says_to_a_real_ai(&person.chat, MONDAY)
            .await
            .is_ok();
        if person.window.cards().is_empty() {
            plain = false;
            let asked = format!("/workflows {MONDAY}");
            let _ = person.window.says_to_a_real_ai(&person.chat, &asked).await;
        }
        let Some(card) = person.window.cards().pop() else {
            line(&format!("round {round}: NO PLAN"));
            person.chat.stop().await;
            continue;
        };
        line(&format!(
            "\nround {round}: planned {}\n  {:?}\n  {:?}",
            if plain {
                "from the words alone"
            } else {
                "with /workflows"
            },
            card.lines,
            person.needs().why_it_waits()
        ));
        let service = person.connects("Notion", &notion).await;
        person.lets(&service, true, false).await;
        if let Some(why) = person.needs().why_it_waits() {
            line(&format!("  the plan needs more than Notion: {why}"));
            person.chat.stop().await;
            continue;
        }
        let before = relay.so_far().await.len();
        let answers = vec![AssumptionAnswer::AsItWas; card.assumptions.len()];
        let came = person
            .window
            .builds_with_a_real_ai(&person.chat, answers)
            .await;
        let asked = relay.so_far().await.split_off(before);
        let Some(row) = person.chat.workflows().await.pop() else {
            line(&format!("  NO WORKFLOW: {came:?}"));
            person.chat.stop().await;
            continue;
        };
        let view = person.chat.open(&row.id).await;
        let right = checks_notion_on_mondays(&view.definition, &service.id);
        built += u32::from(right.is_ok());
        line(&format!(
            "  {} in {:.0} s, {} calls\n  {}",
            right
                .as_ref()
                .map_or_else(Clone::clone, |()| "right".to_owned()),
            asked
                .iter()
                .map(|one| one.took)
                .sum::<Duration>()
                .as_secs_f64(),
            answers_in(&asked).len(),
            view.definition.canonical_json()
        ));

        person.lets(&service, true, true).await;
        person.window.state.workflow_beside = Some((person.window.session(), row.id.clone()));
        let before = relay.so_far().await.len();
        let also = "Also add what you find to my Notion page";
        let _ = person.window.says_to_a_real_ai(&person.chat, also).await;
        let asked = relay.so_far().await.split_off(before);
        let view = person.chat.open(&row.id).await;
        let kinds = crate::workflow_apps_in_chat::does(&view);
        let changes = format!("connected.{}.notion-add-text", service.id);
        let right = kinds.contains(&changes) && view.report.errors().next().is_none();
        added += u32::from(right);
        line(&format!(
            "  {also}: {kinds:?}{}",
            if right { "" } else { "  NOT AS ASKED" }
        ));
        if !right {
            line(&format!("  Sovra: {:?}", answers_in(&asked)));
        }
        person.chat.stop().await;
    }
    line(&format!(
        "\n{built} of {rounds} built as asked, {added} of {rounds} with the addition"
    ));
}
