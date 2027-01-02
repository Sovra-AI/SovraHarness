//! What a paired phone reads and presses on the Code page.
//!
//! A phone rebuilds Code from the labelled elements of an observation
//! (`docs/remote-control.md`, "Code on a phone"). These tests take real observations
//! through the phone's own request path and pin the names and roles the phone apps
//! depend on. The observations are also kept in `tests/fixtures/phone/`, which the
//! phone apps copy and test their readers against; a fixture that no longer says what
//! the page says fails here. Rewrite them with
//! `SOVRA_WRITE_PHONE_FIXTURES=1 cargo test -p sovra-ui --test integration styling::code_phone`.

use super::code_workspace::deliver;
use super::knowledge_profile::settle;
use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, TestAppContext, px, size};
use serde_json::Value;
use sovra_core::{
    Command, Event,
    code::{
        CallKind, CallState, CodeAnswer, CodeCall, CodeCommand, CodeEvent, CodeSessionSummary,
        FileChange, FolderEntry, PermissionMode, TodoItem, TodoStatus,
        question::{QuestionOption, QuestionPrompt, QuestionReply},
        readout,
    },
    development::UiRequest,
    group::DeviceId,
    models::{
        CatalogSnapshot, ModelCommand, ModelConnection, ModelEvent, ModelInfo, ModelKey,
        ModelPreferences, ProviderKind,
    },
    remote_control::{
        ErrorCode, PairedPhone, RemoteCommand, RemoteEvent, RemoteFailure, RemoteState,
    },
};
use sovra_runtime::Client;
use sovra_ui::Shell;
use std::time::{Duration, Instant};

const PHONE: DeviceId = DeviceId([7; 32]);
const REQUEST: &str = "Build a website for our garden club";
/// Where Sovra offers to save the project that request starts.
const SUGGESTED: &str = "/Users/sam/Projects/website-garden-club";

/// The button that opens the project's settings. Its name lists what is under it and
/// starts with `More: `, which is what a phone goes by.
fn more_button(view: &Value) -> String {
    elements(view)
        .iter()
        .filter(|element| element["visible"] == true && element["role"] == "Button")
        .filter_map(|element| element["label"].as_str())
        .find(|label| label.starts_with("More: "))
        .unwrap_or_else(|| panic!("no More button: {}", names(view)))
        .to_owned()
}

/// A window on Code with a phone connected to it.
pub(super) struct Desk {
    pub(super) window: gpui_kit::AnyWindowHandle,
    pub(super) shell: gpui_kit::Entity<Shell>,
    pub(super) commands: async_channel::Receiver<Command>,
    pub(super) events: async_channel::Sender<Event>,
    /// Code commands that arrived while waiting for a reply to the phone.
    code: Vec<CodeCommand>,
    /// Model commands that arrived the same way. A phone changes the chat model
    /// by pressing a named choice, which sends one of these.
    pub(super) models: Vec<ModelCommand>,
}

pub(super) fn project(id: &str, title: &str, folder: &str) -> CodeSessionSummary {
    CodeSessionSummary {
        feature: None,
        last_active: None,
        number: None,
        thinking: sovra_core::ai_tiers::ThinkingLevel::default(),
        id: id.into(),
        title: title.into(),
        folder: folder.into(),
        mode: PermissionMode::Manual,
        model: None,
        draft: String::new(),
        archived: false,
        device: None,
        language: None,
        worktree_root: None,
        project: None,
        engine: None,
        agent: None,
        surface: sovra_core::code::Surface::Transcript,
    }
}

fn file(path: &str, is_folder: bool) -> FolderEntry {
    FolderEntry {
        path: path.into(),
        is_folder,
    }
}

impl Desk {
    pub(super) fn open(cx: &mut TestAppContext, width: f32, height: f32) -> Self {
        let (client, commands, events) = Client::loopback();
        cx.update(|cx| sovra_ui::init(client, cx));
        let mut shell = None;
        let window = cx.open_window(size(px(width), px(height)), |window, cx| {
            let view = cx.new(|cx| Shell::new(0, window, cx));
            shell = Some(view.clone());
            Root::new(view, window, cx)
        });
        let desk = Self {
            window: window.into(),
            shell: shell.expect("the shell was built"),
            commands,
            events,
            code: Vec::new(),
            models: Vec::new(),
        };
        desk.events
            .send_blocking(Event::Skills(sovra_core::skills::SkillEvent::Loaded {
                skills: sovra_core::skills::builtin_skills(),
                issues: Vec::new(),
            }))
            .expect("the shell receives events");
        desk.events
            .send_blocking(Event::RemoteControl(Box::new(RemoteEvent::State(
                RemoteState {
                    generation: Some(PHONE),
                    connected_phone: Some(PHONE),
                    session: Some(PHONE),
                    phones: vec![PairedPhone {
                        device: PHONE,
                        name: "Test phone".into(),
                    }],
                    ..RemoteState::default()
                },
            ))))
            .expect("the shell receives events");
        settle(cx);
        desk
    }

    /// A build request typed in chat: Code opens on its Start page holding it.
    fn ask_in_chat(&mut self, cx: &mut TestAppContext, text: &str) {
        let shell = self.shell.clone();
        cx.update_window(self.window, |_, window, cx| {
            shell.update(cx, |shell, cx| {
                shell.fill_composer_draft(text, window, cx);
                shell.submit_composer(window, cx);
            });
            window.render_frame(cx);
        })
        .expect("the window is open");
        settle(cx);
    }

    fn code(&self, cx: &mut TestAppContext, event: CodeEvent) {
        deliver(&self.events, event, cx);
    }

    /// The runtime answers where the new project of `request` could be saved.
    fn suggest(&self, cx: &mut TestAppContext, request: &str, folder: &str) {
        self.code(
            cx,
            CodeEvent::FolderSuggested {
                name: sovra_core::project_folder_name(request),
                folder: folder.into(),
            },
        );
    }

    /// One step of the phone's own typing: against a fresh look, as its apps do.
    pub(super) fn act(&mut self, cx: &mut TestAppContext, request: UiRequest) {
        let view = self.look(cx);
        self.phone(cx, view["revision"].as_str(), request)
            .unwrap_or_else(|failure| panic!("the step failed: {failure:?}"));
        settle(cx);
    }

    /// The phone replaces what a box holds: press it, select everything, delete, type.
    pub(super) fn fill(&mut self, cx: &mut TestAppContext, label: &str, text: &str) {
        let view = self.look(cx);
        let target = elements(&view)
            .iter()
            .find(|element| element["visible"] == true && element["label"] == label)
            .unwrap_or_else(|| panic!("no box named {label:?}: {}", names(&view)))["target"]
            .as_str()
            .expect("a target")
            .to_owned();
        self.act(cx, UiRequest::Click { target });
        for key in ["secondary-a", "backspace"] {
            self.act(cx, UiRequest::Key { key: key.into() });
        }
        self.act(cx, UiRequest::Type { text: text.into() });
    }

    /// The projects load and the last one reopens behind whatever page is showing.
    pub(super) fn load(&mut self, cx: &mut TestAppContext, projects: &[CodeSessionSummary]) {
        self.code(
            cx,
            CodeEvent::Loaded {
                sessions: projects.to_vec(),
                sandboxed: false,
            },
        );
        self.code(cx, CodeEvent::Opened(projects[0].clone()));
        self.code(
            cx,
            CodeEvent::Folder {
                session_id: projects[0].id.clone(),
                path: String::new(),
                entries: vec![
                    file("src", true),
                    file("README.md", false),
                    file("package.json", false),
                ],
                truncated: false,
            },
        );
        let _ = self.sent();
    }

    /// One request from the phone, answered the way the phone receives it.
    pub(super) fn phone(
        &mut self,
        cx: &mut TestAppContext,
        revision: Option<&str>,
        request: UiRequest,
    ) -> Result<Value, RemoteFailure> {
        self.events
            .send_blocking(Event::RemoteControl(Box::new(RemoteEvent::UiRequest {
                generation: PHONE,
                phone: PHONE,
                session: PHONE,
                request_id: 1,
                revision: revision.map(str::to_owned),
                request,
                deadline: Instant::now() + Duration::from_secs(3),
            })))
            .expect("the shell receives events");
        settle(cx);
        loop {
            match self.commands.try_recv().expect("a reply to the phone") {
                Command::RemoteControl(RemoteCommand::UiReply { result, .. }) => return result,
                Command::Code(command) => self.code.push(command),
                Command::Models(command) => self.models.push(command),
                _ => {}
            }
        }
    }

    /// What the phone sees now.
    pub(super) fn look(&mut self, cx: &mut TestAppContext) -> Value {
        self.phone(cx, None, UiRequest::Inspect {})
            .expect("an observation")
    }

    /// The phone presses the control with this role and name, as its apps do: look,
    /// bring it into the window if the conversation has scrolled it out, press it
    /// against that look.
    pub(super) fn press(&mut self, cx: &mut TestAppContext, role: &str, label: &str) -> Value {
        let mut view = self.look(cx);
        for _ in 0..12 {
            if found(&view, role, label).is_some() {
                break;
            }
            // A press needs its target on screen. More scrolls on its own above the
            // conversation, so the frame that actually clips the control is scrolled.
            let Some(hidden) = anywhere(&view, role, label) else {
                break;
            };
            // The conversation owns what sits at or below its top, including a
            // button the long reply has pushed off the bottom. More sits in its
            // own pane: a setting there can fall past the conversation's top
            // once the model button is in the pane, and it still scrolls there.
            let conversation = found(&view, "Log", readout::CONVERSATION)
                .or_else(|| found(&view, "Group", readout::START));
            let more = found(&view, "Group", readout::MORE);
            let in_more = more.as_ref().is_some_and(|group| center_in(group, hidden));
            let in_talk = !in_more
                && conversation.as_ref().is_some_and(|frame| {
                    number(&hidden["bounds"]["y"]) + 1. >= number(&frame["bounds"]["y"])
                });
            let frame = if in_more {
                // The reply's log can be the smaller frame that also covers a
                // setting. Scrolling it does not move More.
                scroll_frame(&view, hidden)
                    .filter(|frame| {
                        frame["label"] != readout::CONVERSATION && frame["label"] != readout::START
                    })
                    .or(more)
            } else if in_talk {
                conversation
            } else {
                scroll_frame(&view, hidden).or(conversation)
            }
            .unwrap_or_else(|| panic!("{label:?} is off screen with nothing to scroll"));
            let (top, height) = (
                number(&frame["bounds"]["y"]),
                number(&frame["bounds"]["height"]),
            );
            let (y, tall) = (
                number(&hidden["bounds"]["y"]),
                number(&hidden["bounds"]["height"]),
            );
            let below = y + tall - (top + height);
            // Negative lines move down the page.
            let lines = if below > 0. {
                -scroll_lines(below)
            } else {
                scroll_lines(top - y)
            };
            let target = frame["target"].as_str().expect("a target").to_owned();
            self.phone(
                cx,
                view["revision"].as_str(),
                UiRequest::Scroll { target, lines },
            )
            .unwrap_or_else(|failure| panic!("scrolling to {label:?} failed: {failure:?}"));
            settle(cx);
            view = self.look(cx);
        }
        let control = found(&view, role, label)
            .unwrap_or_else(|| panic!("no visible {role} named {label:?}: {}", names(&view)));
        assert!(
            !control["disabled"].as_bool().unwrap_or(false),
            "{role:?} {label:?} is visible but disabled: {}",
            names(&view)
        );
        let target = control["target"].as_str().expect("a target").to_owned();
        self.phone(cx, view["revision"].as_str(), UiRequest::Click { target })
            .unwrap_or_else(|failure| panic!("pressing {label:?} failed: {failure:?}"));
        settle(cx);
        self.look(cx)
    }

    /// The phone presses a control that only works at the computer. Returns what the
    /// phone is told.
    fn refused(&mut self, cx: &mut TestAppContext, role: &str, label: &str) -> String {
        let view = self.look(cx);
        let control = found(&view, role, label)
            .unwrap_or_else(|| panic!("no visible {role} named {label:?}: {}", names(&view)));
        let target = control["target"].as_str().expect("a target").to_owned();
        let failure = self
            .phone(cx, view["revision"].as_str(), UiRequest::Click { target })
            .expect_err("this takes the person at the computer");
        assert_eq!(failure.code, ErrorCode::InvalidRequest);
        settle(cx);
        failure.message
    }

    /// The person presses a control at the computer itself.
    fn here(&self, cx: &mut TestAppContext, id: &str) {
        cx.update_window(self.window, |_, window, cx| {
            window.render_frame(cx);
            window.click(gpui_kit::SharedString::from(id.to_owned()), cx);
            window.render_frame(cx);
        })
        .expect("the window is open");
        settle(cx);
    }

    /// Every Code command sent so far, in order. The Files pane's own requests for a
    /// folder's entries are left out.
    pub(super) fn sent(&mut self) -> Vec<CodeCommand> {
        let mut sent = std::mem::take(&mut self.code);
        sent.extend(
            std::iter::from_fn(|| self.commands.try_recv().ok()).filter_map(
                |command| match command {
                    Command::Code(command) => Some(command),
                    _ => None,
                },
            ),
        );
        sent.retain(|command| !matches!(command, CodeCommand::ListFolder { .. }));
        sent
    }

    /// Chat models the computer can switch to, the named one already in use.
    pub(super) fn offer_models(&self, cx: &mut TestAppContext, names: &[&str], active: &str) {
        let models: Vec<ModelInfo> = names
            .iter()
            .map(|name| ModelInfo {
                id: (*name).into(),
                name: (*name).into(),
                output_modalities: vec!["text".into()],
                ..ModelInfo::default()
            })
            .collect();
        let active_key = models
            .iter()
            .find(|model| model.name == active)
            .expect("the model in use is one of the names")
            .key("local");
        self.events
            .send_blocking(Event::Models(ModelEvent::Loaded {
                connections: vec![ModelConnection::new("local", ProviderKind::Ollama)],
                preferences: ModelPreferences {
                    active: Some(active_key),
                    ..ModelPreferences::default()
                },
            }))
            .expect("the shell receives the models");
        self.events
            .send_blocking(Event::Models(ModelEvent::CatalogLoaded {
                connection_id: "local".into(),
                snapshot: CatalogSnapshot {
                    models,
                    fetched_at: 1,
                },
                cached: false,
            }))
            .expect("the shell receives the catalog");
        settle(cx);
    }

    /// Models a press asked to switch the chat to.
    fn activated(&mut self) -> Vec<ModelKey> {
        std::mem::take(&mut self.models)
            .into_iter()
            .filter_map(|command| match command {
                ModelCommand::Activate { key } => Some(key),
                _ => None,
            })
            .collect()
    }
}

pub(super) fn elements(view: &Value) -> &[Value] {
    view["elements"].as_array().expect("elements")
}

/// The visible element with this role and exactly this name.
pub(super) fn found<'a>(view: &'a Value, role: &str, label: &str) -> Option<&'a Value> {
    elements(view).iter().find(|element| {
        element["visible"] == true && element["role"] == role && element["label"] == label
    })
}

/// The element with this role and exactly this name, on screen or scrolled out of it.
pub(super) fn anywhere<'a>(view: &'a Value, role: &str, label: &str) -> Option<&'a Value> {
    elements(view)
        .iter()
        .find(|element| element["role"] == role && element["label"] == label)
}

/// How many lines cover this distance on the page, one more for good measure.
#[expect(
    clippy::cast_possible_truncation,
    reason = "a whole number between 0 and 100"
)]
fn scroll_lines(distance: f64) -> i16 {
    (distance / 20.).ceil().clamp(0., 100.) as i16 + 1
}

/// Answers the load that opening Code asks for, and any choice a picker saved
/// while it was first shown, so the session controls can be pressed. Loading
/// the sessions again resumes the open project, and one answer can make the
/// next picker save, so this repeats until the computer is quiet.
fn acknowledge_session_setup(desk: &mut Desk, cx: &mut TestAppContext) {
    for _ in 0..8 {
        let Some(command) = desk.sent().into_iter().rev().find(|command| {
            matches!(
                command,
                CodeCommand::Load
                    | CodeCommand::SetModel { .. }
                    | CodeCommand::SetLanguage { .. }
                    | CodeCommand::SetThinking { .. }
                    | CodeCommand::SetEngine { .. }
                    | CodeCommand::SetAgent { .. }
                    | CodeCommand::SetDevice { .. }
                    | CodeCommand::Resume { .. }
            )
        }) else {
            return;
        };
        match command {
            // Opening the Code tab asks for the sessions again. Until that load is
            // answered, every session control, including the model button, stays disabled.
            CodeCommand::Load => desk.code(
                cx,
                CodeEvent::Loaded {
                    sessions: vec![project(
                        "garden",
                        "Garden site",
                        "/Users/sam/Projects/garden-site",
                    )],
                    sandboxed: false,
                },
            ),
            CodeCommand::SetModel { session_id, model } => {
                desk.code(cx, CodeEvent::ModelChanged { session_id, model });
            }
            CodeCommand::SetLanguage {
                session_id,
                language,
            } => desk.code(
                cx,
                CodeEvent::LanguageChanged {
                    session_id,
                    language,
                },
            ),
            CodeCommand::SetThinking { session_id, level } => {
                desk.code(cx, CodeEvent::ThinkingChanged { session_id, level });
            }
            CodeCommand::SetEngine { session_id, engine } => {
                desk.code(cx, CodeEvent::EngineChanged { session_id, engine });
            }
            CodeCommand::SetAgent { session_id, agent } => {
                desk.code(cx, CodeEvent::AgentChanged { session_id, agent });
            }
            CodeCommand::SetDevice { session_id, device } => {
                desk.code(cx, CodeEvent::DeviceChanged { session_id, device });
            }
            CodeCommand::Resume { session_id } => desk.code(
                cx,
                CodeEvent::Opened(project(
                    &session_id,
                    "Garden site",
                    "/Users/sam/Projects/garden-site",
                )),
            ),
            _ => return,
        }
    }
}

fn number(value: &Value) -> f64 {
    value.as_f64().expect("a number")
}

/// Whether `child`'s centre lies inside `frame`. More reports its full contents,
/// including settings the pane has clipped, so this is how a setting is told apart
/// from a conversation control that merely sits lower on the screen.
fn center_in(frame: &Value, child: &Value) -> bool {
    let x = number(&child["bounds"]["x"]) + number(&child["bounds"]["width"]) / 2.;
    let y = number(&child["bounds"]["y"]) + number(&child["bounds"]["height"]) / 2.;
    let left = number(&frame["bounds"]["x"]);
    let top = number(&frame["bounds"]["y"]);
    x >= left
        && x <= left + number(&frame["bounds"]["width"])
        && y >= top
        && y <= top + number(&frame["bounds"]["height"])
}

/// The visible element that clips `hidden`. More has its own scroll above the
/// conversation, and that is the frame a phone moves to reach a setting under it.
fn scroll_frame<'a>(view: &'a Value, hidden: &Value) -> Option<&'a Value> {
    let y = number(&hidden["bounds"]["y"]);
    let bottom = y + number(&hidden["bounds"]["height"]);
    let mid_x = number(&hidden["bounds"]["x"]) + number(&hidden["bounds"]["width"]) / 2.;
    elements(view)
        .iter()
        .filter(|element| element["visible"] == true && element["target"].is_string())
        .filter(|element| {
            let top = number(&element["bounds"]["y"]);
            let height = number(&element["bounds"]["height"]);
            let left = number(&element["bounds"]["x"]);
            let width = number(&element["bounds"]["width"]);
            let covers = mid_x >= left && mid_x <= left + width;
            // The control hangs out of the bottom of this frame. A frame that
            // merely sits lower on the page is not what scrolls it into view.
            let clips = top <= y + 1. && bottom > top + height + 1.;
            covers && clips && height >= 80. && width >= 80.
        })
        .min_by(|left, right| {
            let area = |element: &Value| {
                number(&element["bounds"]["width"]) * number(&element["bounds"]["height"])
            };
            area(left)
                .partial_cmp(&area(right))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
}

/// The names of the elements with this role, in the order reported. A conversation is
/// read whole, so what has scrolled out of the window counts.
fn named(view: &Value, role: &str) -> Vec<String> {
    elements(view)
        .iter()
        .filter(|element| element["role"] == role)
        .filter_map(|element| element["label"].as_str().map(str::to_owned))
        .collect()
}

/// Every visible role and name, for a failure message.
pub(super) fn names(view: &Value) -> String {
    elements(view)
        .iter()
        .filter(|element| element["visible"] == true && !element["label"].is_null())
        .map(|element| format!("{}:{}", element["role"], element["label"]))
        .collect::<Vec<_>>()
        .join(" | ")
}

/// Whether the page has this, on screen or scrolled out of it.
pub(super) fn has(view: &Value, role: &str, label: &str) -> bool {
    elements(view)
        .iter()
        .any(|element| element["role"] == role && element["label"] == label)
}

/// What an observation says, without where things are: that depends on the fonts of
/// the computer the test runs on, and a running clock is never the same twice.
pub(super) fn said(view: &Value) -> Vec<(String, String)> {
    let mut said: Vec<_> = elements(view)
        .iter()
        .filter(|element| element["role"] != "Timer")
        .filter_map(|element| {
            let label = element["label"].as_str()?;
            Some((
                element["role"].as_str().unwrap_or_default().to_owned(),
                label.to_owned(),
            ))
        })
        .collect();
    said.sort();
    said.dedup();
    said
}

/// What a revision is made of, per element: what must not change between a look
/// and a press.
fn facts(view: &Value) -> std::collections::BTreeMap<String, String> {
    elements(view)
        .iter()
        .map(|element| {
            let role = element["role"].as_str();
            let name = (role.is_some() && !sovra_core::development::is_reading_role(role))
                .then(|| element["label"].as_str())
                .flatten();
            (
                element["target"].as_str().unwrap_or_default().to_owned(),
                format!(
                    "{role:?} {name:?} disabled={} checked={} selected={} expanded={}",
                    element["disabled"],
                    element["checked"],
                    element["selected"],
                    element["expanded"]
                ),
            )
        })
        .collect()
}

/// The elements whose facts differ between two looks, for a failure message.
fn differences(before: &Value, after: &Value) -> String {
    let (before, after) = (facts(before), facts(after));
    let mut lines = Vec::new();
    for (target, fact) in &before {
        match after.get(target) {
            None => lines.push(format!("gone: {target} {fact}")),
            Some(now) if now != fact => lines.push(format!("changed: {target} {fact} -> {now}")),
            Some(_) => {}
        }
    }
    for (target, fact) in &after {
        if !before.contains_key(target) {
            lines.push(format!("new: {target} {fact}"));
        }
    }
    lines.join("\n")
}

/// Keeps the observation for the phone apps' tests, or checks that the kept one still
/// says what the page says.
pub(super) fn keep(name: &str, view: &Value) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/phone")
        .join(format!("{name}.json"));
    if std::env::var_os("SOVRA_WRITE_PHONE_FIXTURES").is_some() {
        std::fs::create_dir_all(path.parent().expect("a folder")).expect("the fixture folder");
        let mut text = serde_json::to_string_pretty(view).expect("JSON");
        text.push('\n');
        std::fs::write(&path, text).expect("the fixture is written");
        return;
    }
    let kept = std::fs::read_to_string(&path).unwrap_or_else(|_| {
        panic!("{name}.json is missing; write the fixtures as this file's header says")
    });
    let kept: Value = serde_json::from_str(&kept).expect("the fixture is JSON");
    assert_eq!(
        said(&kept),
        said(view),
        "{name}.json no longer says what the page says. Rewrite the fixtures as this file's \
         header says and copy them to the phone apps."
    );
}

fn step(id: &str, kind: CallKind, summary: &str, state: CallState) -> CodeCall {
    CodeCall {
        request: None,
        more_changes: Vec::new(),
        call_id: id.into(),
        kind,
        summary: summary.into(),
        state,
        note: None,
        output: String::new(),
        change: None,
    }
}

fn call(session: &str, call: CodeCall) -> CodeEvent {
    CodeEvent::Call {
        session_id: session.into(),
        call,
    }
}

const BEFORE: &str = "const title = 'Hello';\nexport function greet() {\n  return title;\n}\n";
const AFTER: &str =
    "const title = 'Garden club';\nexport function greet() {\n  return `Welcome to ${title}`;\n}\n";

/// The whole journey a phone makes through Code at a laptop-sized window: a request
/// from chat, choosing the project, watching the helper work, allowing a change,
/// answering a question, reading the result, the files and a change.
#[gpui_kit::test]
fn a_phone_reads_and_drives_code_from_start_to_finished_change(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, 1280., 820.);
    desk.ask_in_chat(cx, REQUEST);
    let garden = project("garden", "Garden site", "/Users/sam/Projects/garden-site");
    let recipes = project("recipes", "Recipe box", "/Users/sam/Projects/recipe-box");
    // Put away: its project stays in the list.
    let blog = CodeSessionSummary {
        number: None,
        archived: true,
        ..project("blog", "Old blog", "/Users/sam/Projects/old-blog")
    };
    desk.load(cx, &[garden, recipes, blog]);

    desk.suggest(cx, REQUEST, SUGGESTED);

    // The Start page asks where to save: the request waits, said in full, with the
    // folder Sovra suggests and where else it can go.
    let start = desk.look(cx);
    assert!(
        has(&start, "Group", readout::WORKSPACE),
        "{}",
        names(&start)
    );
    assert!(has(&start, "Group", readout::START));
    assert!(has(&start, "Heading", readout::start_title(true)));
    assert!(has(
        &start,
        "Note",
        &readout::waiting_request(REQUEST, true)
    ));
    // What a box holds is not reported: the folder in it is said beside it.
    assert!(
        has(&start, "Note", &readout::save_place(SUGGESTED)),
        "{}",
        names(&start)
    );
    assert!(has(&start, "Button", "Start here"));
    assert!(has(&start, "Button", "Choose another folder…"));
    assert!(has(&start, "Button", "Keep working on Garden site"));
    assert!(
        elements(&start)
            .iter()
            .any(|element| element["visible"] == true
                && element["label"] == readout::SAVE_FOLDER_BOX),
        "{}",
        names(&start)
    );
    assert!(!has(&start, "Log", readout::CONVERSATION));
    keep("code-start-request", &start);

    // Projects: every project by name and the one open marked. The sessions are not
    // here: a phone lists them from the agents it is told about.
    let projects = desk.press(cx, "Button", "Projects");
    assert!(has(&projects, "List", readout::PROJECTS));
    assert!(has(&projects, "Button", "Project garden-site, showing"));
    assert!(has(&projects, "Button", "Show project recipe-box"));
    assert!(has(&projects, "Button", "Show project old-blog"));
    for gone in ["Resume Garden site", "Restore Old blog", "Archived"] {
        assert!(!has(&projects, "Button", gone), "{gone}");
    }
    keep("code-projects", &projects);
    desk.press(cx, "Button", "Projects");

    // Keep working: the request goes to the open project and the helper starts.
    desk.press(cx, "Button", "Keep working on Garden site");
    assert!(desk.sent().contains(&CodeCommand::Send {
        session_id: "garden".into(),
        prompt: REQUEST.into(),
    }));
    desk.code(
        cx,
        CodeEvent::TurnStarted {
            session_id: "garden".into(),
            prompt: REQUEST.into(),
        },
    );
    let reply = format!(
        "I'll set up the **garden club** site.\n\n```js\nexport const title = 'Garden club';\n```\n\n{}",
        "Each page gets its own file so it stays easy to change. ".repeat(40)
    );
    desk.code(
        cx,
        CodeEvent::Delta {
            session_id: "garden".into(),
            thinking: false,
            text: reply.clone(),
        },
    );
    desk.code(
        cx,
        CodeEvent::Todos {
            session_id: "garden".into(),
            items: vec![
                TodoItem {
                    content: "Read the project".into(),
                    status: TodoStatus::Completed,
                },
                TodoItem {
                    content: "Write the home page".into(),
                    status: TodoStatus::InProgress,
                },
                TodoItem {
                    content: "Add the sign-up form".into(),
                    status: TodoStatus::Pending,
                },
            ],
        },
    );
    let mut read = step(
        "c-read",
        CallKind::Look,
        "Read package.json",
        CallState::Done,
    );
    read.output = "{\n  \"name\": \"garden-site\"\n}\n".into();
    desk.code(cx, call("garden", read));
    let mut install = step(
        "c-install",
        CallKind::Command,
        "Run: npm install",
        CallState::Running,
    );
    install.output = "added 12 packages\nauditing dependencies\nfound 0 vulnerabilities\n".into();
    desk.code(cx, call("garden", install.clone()));
    let working = desk.look(cx);
    assert!(
        has(&working, "Log", readout::CONVERSATION),
        "{}",
        names(&working)
    );
    assert!(has(&working, "Comment", REQUEST));
    // A long reply arrives whole: a phone must not show a reply cut short.
    assert!(reply.chars().count() > 1024);
    assert!(has(&working, "Article", &reply));
    assert!(has(&working, "ListItem", "Read package.json · Done"));
    assert!(has(&working, "ListItem", "Run: npm install · Running"));
    assert!(has(&working, "List", readout::PLAN));
    assert!(has(&working, "ListItem", "Write the home page · Doing now"));
    assert!(has(&working, "ListItem", "Read the project · Done"));
    assert!(has(&working, "ListItem", "Add the sign-up form · To do"));
    assert!(
        named(&working, "Terminal")
            .iter()
            .any(|output| output.contains("found 0 vulnerabilities")),
        "{}",
        names(&working)
    );
    // What the helper is doing now, in words.
    assert!(
        named(&working, "Status")
            .iter()
            .any(|status| status.contains("npm install")),
        "{}",
        names(&working)
    );
    assert!(has(&working, "Button", "Stop"));
    assert!(has(
        &working,
        "Button",
        &readout::mode_chip_label("Ask first")
    ));
    assert!(!has(&working, "RadioGroup", readout::MODES));
    keep("code-working", &working);

    // Text still being written does not make Stop unusable: a look taken while the
    // helper writes is still good for pressing it after more text, more output and
    // the scrolling they cause.
    desk.code(
        cx,
        CodeEvent::Delta {
            session_id: "garden".into(),
            thinking: false,
            text: "Next, the sign-up form.".into(),
        },
    );
    let writing = desk.look(cx);
    let stop = found(&writing, "Button", "Stop").expect("Stop")["target"]
        .as_str()
        .expect("a target")
        .to_owned();
    desk.code(
        cx,
        CodeEvent::Delta {
            session_id: "garden".into(),
            thinking: false,
            text: " One more page for the sign-up form.".repeat(40),
        },
    );
    install.output.push_str("building\nbundling 14 modules\n");
    desk.code(cx, call("garden", install.clone()));
    let later = desk.look(cx);
    assert_ne!(
        named(&writing, "Article"),
        named(&later, "Article"),
        "more text arrived"
    );
    assert_eq!(
        writing["revision"],
        later["revision"],
        "text being written changed the revision:\n{}",
        differences(&writing, &later)
    );
    desk.phone(
        cx,
        writing["revision"].as_str(),
        UiRequest::Click { target: stop },
    )
    .expect("Stop is pressed while the helper writes");
    assert!(desk.sent().contains(&CodeCommand::Stop {
        session_id: "garden".into()
    }));
    install.state = CallState::Done;
    desk.code(cx, call("garden", install));

    // A change that needs a yes: what it is, why it asks, the change itself, and the
    // answers, including the optional choices.
    let mut edit = step(
        "c-edit",
        CallKind::Change,
        "Edit src/app.js",
        CallState::Asking,
    );
    edit.note = Some("You chose Ask first, so it checks with you.".into());
    edit.change = Some(FileChange::between("src/app.js", Some(BEFORE), AFTER));
    desk.code(cx, call("garden", edit.clone()));
    let approval = desk.look(cx);
    assert!(has(
        &approval,
        "ListItem",
        "Edit src/app.js · Waiting for you"
    ));
    assert!(has(
        &approval,
        "Note",
        "You chose Ask first, so it checks with you."
    ));
    let change = readout::change_text(edit.change.as_ref().expect("a change"));
    assert!(change.starts_with("Changes to src/app.js\n"));
    assert!(change.contains("\n+ const title = 'Garden club';"));
    assert!(change.contains("\n− const title = 'Hello';"));
    assert!(has(&approval, "Figure", &change), "{}", names(&approval));
    assert!(has(&approval, "Button", "Allow: Edit src/app.js"));
    assert!(!has(&approval, "Button", "Always allow: Edit src/app.js"));
    assert!(!has(&approval, "Button", "Allow all edits"));
    assert!(has(&approval, "Button", "More choices"));
    assert!(has(&approval, "Button", "Decline"));
    // The reader was at the end of the conversation, so the step that waits for
    // them is kept in view with its answers. (Text laid out a frame after it
    // arrived used to push it out of the window.)
    assert_eq!(
        anywhere(&approval, "Button", "Allow: Edit src/app.js").expect("Allow")["visible"],
        true,
        "a step that arrives for a reader at the end stays in view"
    );
    keep("code-approval", &approval);
    // A press against an old look is refused once the answers have appeared.
    let allow = anywhere(&approval, "Button", "Allow: Edit src/app.js").expect("Allow")["target"]
        .as_str()
        .expect("a target")
        .to_owned();
    assert_eq!(
        desk.phone(
            cx,
            working["revision"].as_str(),
            UiRequest::Click { target: allow },
        )
        .expect_err("the page is not the one looked at")
        .code,
        ErrorCode::StaleObservation
    );
    let expanded = desk.press(cx, "Button", "More choices");
    for label in [
        "Always allow: Edit src/app.js",
        "Allow all edits",
        "Tell it what to do instead",
        "Fewer choices",
    ] {
        assert!(has(&expanded, "Button", label), "{}", names(&expanded));
    }
    keep("code-approval-more", &expanded);
    desk.press(cx, "Button", "Fewer choices");
    desk.press(cx, "Button", "Allow: Edit src/app.js");
    assert!(desk.sent().contains(&CodeCommand::Answer {
        session_id: "garden".into(),
        call_id: "c-edit".into(),
        answer: CodeAnswer::Allow,
    }));
    edit.state = CallState::Done;
    edit.note = None;
    desk.code(cx, call("garden", edit));

    // A question: what is asked, each answer, and Skip.
    desk.code(
        cx,
        call(
            "garden",
            step("c-ask", CallKind::Look, "Ask: Sign-ups", CallState::Running),
        ),
    );
    desk.code(
        cx,
        CodeEvent::Question {
            session_id: "garden".into(),
            call_id: "c-ask".into(),
            questions: Some(vec![QuestionPrompt {
                question: "Where should sign-ups be kept?".into(),
                header: "Sign-ups".into(),
                options: vec![
                    QuestionOption {
                        label: "A file".into(),
                        description: "One file in the project".into(),
                    },
                    QuestionOption {
                        label: "A database".into(),
                        description: "Better for many people".into(),
                    },
                ],
                multiple: false,
            }]),
        },
    );
    let question = desk.look(cx);
    assert!(has(
        &question,
        "Legend",
        "Sign-ups: Where should sign-ups be kept?"
    ));
    assert!(has(&question, "Button", "Sign-ups: A file"));
    assert!(has(&question, "Button", "Sign-ups: A database"));
    assert!(has(&question, "Button", "Skip"));
    keep("code-question", &question);
    desk.press(cx, "Button", "Sign-ups: A file");
    assert!(desk.sent().contains(&CodeCommand::AnswerQuestion {
        session_id: "garden".into(),
        call_id: "c-ask".into(),
        reply: QuestionReply::Answered(vec![vec!["A file".into()]]),
    }));
    desk.code(
        cx,
        CodeEvent::Question {
            session_id: "garden".into(),
            call_id: "c-ask".into(),
            questions: None,
        },
    );
    desk.code(
        cx,
        call(
            "garden",
            step("c-ask", CallKind::Look, "Ask: Sign-ups", CallState::Done),
        ),
    );

    // Finished: what changed, the way to undo it, and Send for the next request.
    desk.code(
        cx,
        CodeEvent::Notice {
            session_id: "garden".into(),
            text: "Older messages were summarised to make room.".into(),
        },
    );
    desk.code(
        cx,
        CodeEvent::TurnEnded {
            session_id: "garden".into(),
            error: None,
            undoable: true,
        },
    );
    let done = desk.look(cx);
    assert!(
        has(&done, "Note", "Changed 1 file · +2 −2"),
        "{}",
        names(&done)
    );
    assert!(has(
        &done,
        "Note",
        "Older messages were summarised to make room."
    ));
    assert!(has(&done, "Button", "Undo changes"));
    assert!(has(&done, "Button", "Send"));
    assert!(!has(&done, "Button", "Stop"));
    assert!(has(&done, "Button", "Run this project"));
    assert!(has(&done, "Button", &readout::project_label("garden-site")));
    // A finished step with something to show says it is closed, and opens.
    let closed = found(&done, "ListItem", "Edit src/app.js · Done").expect("the step");
    assert_eq!(closed["expanded"], false);
    assert_eq!(named(&done, "Figure"), Vec::<String>::new());
    let opened = desk.press(cx, "ListItem", "Edit src/app.js · Done");
    assert_eq!(
        found(&opened, "ListItem", "Edit src/app.js · Done").expect("the step")["expanded"],
        true
    );
    assert!(has(&opened, "Figure", &change), "{}", names(&opened));
    keep("code-done", &opened);

    // How much the helper asks: the button opens the choices, the chosen one is said,
    // and pressing another sets it.
    let modes = desk.press(cx, "Button", &readout::mode_chip_label("Ask first"));
    assert!(
        has(&modes, "RadioGroup", readout::MODES),
        "{}",
        names(&modes)
    );
    let chosen: Vec<_> = elements(&modes)
        .iter()
        .filter(|element| element["role"] == "Button" && element["checked"] == true)
        .filter_map(|element| element["label"].as_str())
        .filter(|label| label.starts_with("Ask first: "))
        .collect();
    assert_eq!(chosen.len(), 1, "{}", names(&modes));
    let edits = elements(&modes)
        .iter()
        .filter_map(|element| element["label"].as_str())
        .find(|label| label.starts_with("Edits allowed: "))
        .expect("the Edits allowed choice")
        .to_owned();
    keep("code-modes", &modes);
    let after = desk.press(cx, "Button", &edits);
    assert!(!has(&after, "RadioGroup", readout::MODES));
    assert!(desk.sent().contains(&CodeCommand::SetMode {
        session_id: "garden".into(),
        mode: PermissionMode::AcceptEdits,
    }));
    desk.code(
        cx,
        CodeEvent::ModeChanged {
            session_id: "garden".into(),
            mode: PermissionMode::AcceptEdits,
        },
    );
    let after = desk.look(cx);
    assert!(has(
        &after,
        "Button",
        &readout::mode_chip_label("Edits allowed")
    ));

    // The project's settings open above the conversation and close again.
    let more_name = more_button(&after);
    let more = desk.press(cx, "Button", &more_name);
    assert!(has(&more, "Group", readout::MORE), "{}", names(&more));
    assert!(has(&more, "Button", "Rename"));
    assert!(has(&more, "Button", sovra_core::code::more::ARCHIVE));
    // The session's name over its conversation, then the parts in a fixed order: the
    // everyday ones first, Advanced closed.
    let headings = named(&more, "Heading");
    assert_eq!(
        headings,
        [
            "Garden site",
            sovra_core::code::more::MoreSection::HowItWorks.title(),
            sovra_core::code::more::MoreSection::Saving.title(),
        ],
        "{}",
        names(&more)
    );
    assert_eq!(
        anywhere(&more, "Button", sovra_core::code::more::ADVANCED_BUTTON)
            .expect("the Advanced button")["checked"],
        false
    );
    // Each setting says what it is set to: a picker's own text is never reported.
    for setting in [
        "Who does the coding: Sovra",
        "Code session model: Same as chat",
        "How much the helper thinks: Think a little",
        "How much it asks: Edits allowed",
    ] {
        assert!(
            has(&more, "ComboBox", setting),
            "{setting}: {}",
            names(&more)
        );
    }
    assert!(!has(
        &more,
        "ComboBox",
        "Language for new code: Let the helper decide"
    ));
    keep("code-more", &more);
    // Advanced opens with one press and holds the rest.
    let advanced = desk.press(cx, "Button", sovra_core::code::more::ADVANCED_BUTTON);
    assert_eq!(
        anywhere(&advanced, "Button", sovra_core::code::more::ADVANCED_BUTTON)
            .expect("the Advanced button")["checked"],
        true
    );
    for setting in [
        "Helper style: Project default",
        "Language for new code: Let the helper decide",
    ] {
        assert!(
            has(&advanced, "ComboBox", setting),
            "{setting}: {}",
            names(&advanced)
        );
    }
    for button in ["Show thinking", "Copy draft", "Instructions · 0"] {
        assert!(
            has(&advanced, "Button", button),
            "{button}: {}",
            names(&advanced)
        );
    }
    keep("code-more-advanced", &advanced);
    desk.press(cx, "Button", sovra_core::code::more::ADVANCED_BUTTON);
    // A setting opens its choices, each one something to press.
    let choices = desk.press(cx, "ComboBox", "How much the helper thinks: Think a little");
    keep("code-more-choices", &choices);
    // The choices themselves are not reported, but the picker's own search box is: a
    // phone picks one by typing its name there and pressing Enter.
    assert_eq!(
        anywhere(
            &choices,
            "ComboBox",
            "How much the helper thinks: Think a little"
        )
        .expect("the picker")["expanded"],
        true
    );
    let search = elements(&choices)
        .iter()
        .find(|element| element["visible"] == true && element["label"] == "Search...")
        .unwrap_or_else(|| panic!("no search box in the open picker: {}", names(&choices)))["target"]
        .as_str()
        .expect("a target")
        .to_owned();
    desk.phone(
        cx,
        choices["revision"].as_str(),
        UiRequest::Click { target: search },
    )
    .expect("the search box takes the keyboard");
    let view = desk.look(cx);
    desk.phone(
        cx,
        view["revision"].as_str(),
        UiRequest::Type {
            text: "Think hard".into(),
        },
    )
    .expect("the choice is typed");
    settle(cx);
    let view = desk.look(cx);
    desk.phone(
        cx,
        view["revision"].as_str(),
        UiRequest::Key {
            key: "enter".into(),
        },
    )
    .expect("Enter chooses it");
    settle(cx);
    let sent = desk.sent();
    assert!(
        sent.contains(&CodeCommand::SetThinking {
            session_id: "garden".into(),
            level: sovra_core::ai_tiers::ThinkingLevel::High,
        }),
        "{sent:?}"
    );
    desk.code(
        cx,
        CodeEvent::ThinkingChanged {
            session_id: "garden".into(),
            level: sovra_core::ai_tiers::ThinkingLevel::High,
        },
    );
    let set = desk.look(cx);
    assert!(
        has(&set, "ComboBox", "How much the helper thinks: Think hard"),
        "{}",
        names(&set)
    );
    let closed = desk.press(cx, "Button", &more_name);
    assert!(!has(&closed, "Group", readout::MORE));

    // Files, beside the conversation at this width: the tree and what the helper changed.
    let opened = desk.press(cx, "Button", readout::FILES);
    assert!(has(&opened, "Group", readout::FILES));
    assert!(has(&opened, "Button", "Folder src"));
    assert!(has(&opened, "Button", "Open README.md"));
    assert!(has(&opened, "Button", "1 changed by the helper"));
    let changes = desk.press(cx, "Button", "1 changed by the helper");
    assert!(has(&changes, "Button", "See the change to app.js"));
    keep("code-files", &changes);

    // The change opens in the viewer; File shows the file itself.
    desk.press(cx, "Button", "See the change to app.js");
    assert!(desk.sent().contains(&CodeCommand::OpenFile {
        session_id: "garden".into(),
        path: "src/app.js".into(),
    }));
    desk.code(
        cx,
        CodeEvent::FileOpened {
            session_id: "garden".into(),
            path: "src/app.js".into(),
            text: AFTER.into(),
        },
    );
    let viewer = desk.look(cx);
    assert!(has(&viewer, "Group", readout::VIEWER), "{}", names(&viewer));
    assert!(has(&viewer, "Figure", &change));
    assert!(has(&viewer, "Button", "File"));
    keep("code-viewer-change", &viewer);
    let file = desk.press(cx, "Button", "File");
    assert!(
        has(&file, "Code", &readout::file_text("src/app.js", AFTER)),
        "{}",
        names(&file)
    );
    assert!(has(&file, "Button", "Changes"));
    keep("code-viewer-file", &file);
}

/// In a narrow window Code shows one pane at a time; the phone reads whichever it is
/// and finds the way back.
#[gpui_kit::test]
fn a_phone_reads_code_in_a_narrow_window(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, 700., 600.);
    cx.update_window(desk.window, |_, window, cx| {
        desk.shell.update(cx, |shell, cx| {
            shell.select_tab(sovra_core::NavTab::Code, cx);
        });
        window.render_frame(cx);
    })
    .expect("the window is open");
    settle(cx);
    let garden = project("garden", "Garden site", "/Users/sam/Projects/garden-site");
    desk.load(cx, std::slice::from_ref(&garden));
    desk.code(
        cx,
        CodeEvent::TurnStarted {
            session_id: "garden".into(),
            prompt: "Add a contact page".into(),
        },
    );
    desk.code(
        cx,
        CodeEvent::Delta {
            session_id: "garden".into(),
            thinking: false,
            text: "The contact page is in `contact.html`.".into(),
        },
    );
    let mut edit = step(
        "c-new",
        CallKind::Change,
        "Write contact.html",
        CallState::Done,
    );
    edit.change = Some(FileChange::between(
        "contact.html",
        None,
        "<h1>Contact us</h1>\n",
    ));
    desk.code(cx, call("garden", edit));
    desk.code(
        cx,
        CodeEvent::TurnEnded {
            session_id: "garden".into(),
            error: None,
            undoable: true,
        },
    );
    let conversation = desk.look(cx);
    assert!(
        has(&conversation, "Log", readout::CONVERSATION),
        "{}",
        names(&conversation)
    );
    assert!(has(&conversation, "Comment", "Add a contact page"));
    assert!(has(
        &conversation,
        "Article",
        "The contact page is in `contact.html`."
    ));
    assert!(!has(&conversation, "Group", readout::FILES));
    keep("code-narrow-conversation", &conversation);

    // Files takes the pane; Close gives the conversation back.
    let files = desk.press(cx, "Button", "Files");
    assert!(has(&files, "Group", readout::FILES), "{}", names(&files));
    assert!(!has(&files, "Log", readout::CONVERSATION));
    assert!(has(&files, "Button", "Open README.md"));
    assert!(has(&files, "Button", "Close"));
    keep("code-narrow-files", &files);
    let back = desk.press(cx, "Button", "Close");
    assert!(has(&back, "Log", readout::CONVERSATION));
}

/// A request from chat asks where to save its new project. A phone reads the folder
/// Sovra suggests and starts there in one press.
#[gpui_kit::test]
fn a_phone_starts_a_new_project_in_the_folder_sovra_suggests(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, 1280., 820.);
    desk.ask_in_chat(cx, REQUEST);
    desk.load(
        cx,
        &[project(
            "garden",
            "Garden site",
            "/Users/sam/Projects/garden-site",
        )],
    );
    // Until Sovra has a folder to offer, the page says there is none yet.
    let waiting = desk.look(cx);
    assert!(has(&waiting, "Heading", readout::start_title(true)));
    assert!(
        has(&waiting, "Note", readout::NO_SAVE_PLACE),
        "{}",
        names(&waiting)
    );
    assert!(!has(&waiting, "Button", "Start here"));
    desk.suggest(cx, REQUEST, SUGGESTED);
    let start = desk.look(cx);
    assert!(
        has(&start, "Note", &readout::save_place(SUGGESTED)),
        "{}",
        names(&start)
    );
    let _ = desk.sent();
    desk.press(cx, "Button", "Start here");
    assert!(desk.sent().contains(&CodeCommand::Open {
        folder: SUGGESTED.into()
    }));
}

/// In a small Sovra window the Start page scrolls, and what is under its edge is
/// reported without being on screen. The phone scrolls the page to reach it.
#[gpui_kit::test]
fn a_phone_reaches_start_here_under_the_edge_of_a_small_window(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, 640., 420.);
    desk.ask_in_chat(cx, REQUEST);
    desk.load(
        cx,
        &[project(
            "garden",
            "Garden site",
            "/Users/sam/Projects/garden-site",
        )],
    );
    desk.suggest(cx, REQUEST, SUGGESTED);
    let start = desk.look(cx);
    assert!(has(&start, "Group", readout::START), "{}", names(&start));
    // Said, though not on screen: the phone still shows the folder and the button.
    assert!(anywhere(&start, "Note", &readout::save_place(SUGGESTED)).is_some());
    assert!(anywhere(&start, "Button", "Start here").is_some());
    assert!(
        found(&start, "Button", "Start here").is_none(),
        "this window is meant to be too small to show the button: {}",
        names(&start)
    );
    keep("code-start-small", &start);
    let _ = desk.sent();
    desk.press(cx, "Button", "Start here");
    assert!(desk.sent().contains(&CodeCommand::Open {
        folder: SUGGESTED.into()
    }));
}

/// "Choose a folder…" opens a window of the computer's own. Pressed from a phone it
/// must not: nobody there could see it or close it. Another place is typed instead,
/// over the folder Sovra suggested.
#[gpui_kit::test]
fn the_folder_picker_never_opens_for_a_phone(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, 1280., 820.);
    desk.ask_in_chat(cx, REQUEST);
    desk.load(
        cx,
        &[project(
            "garden",
            "Garden site",
            "/Users/sam/Projects/garden-site",
        )],
    );
    desk.suggest(cx, REQUEST, SUGGESTED);
    let _ = desk.sent();
    let after = desk.press(cx, "Button", "Choose another folder…");
    // No "Choose a project folder…" wait, and the page says what to do instead.
    assert!(!has(&after, "Status", "Choose a project folder…"));
    assert!(
        named(&after, "Alert")
            .iter()
            .any(|alert| alert.starts_with("Type the folder's path")),
        "{}",
        names(&after)
    );
    assert_eq!(desk.sent(), Vec::<CodeCommand>::new());
    // The phone types another place over the suggestion, and the page says it back.
    desk.fill(cx, readout::SAVE_FOLDER_BOX, "~/Projects/garden-club");
    let typed = desk.look(cx);
    assert!(
        has(
            &typed,
            "Note",
            &readout::save_place("~/Projects/garden-club")
        ),
        "{}",
        names(&typed)
    );
    // Enter opens it, and the waiting request goes with it.
    desk.act(
        cx,
        UiRequest::Key {
            key: "enter".into(),
        },
    );
    assert!(desk.sent().contains(&CodeCommand::OpenTyped {
        folder: "~/Projects/garden-club".into()
    }));
}

#[gpui_kit::test]
fn chat_model_search_reaches_past_the_first_page(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, 640., 420.);
    let catalog: Vec<_> = (0..65).map(|i| format!("Writer {i:02}")).collect();
    desk.offer_models(
        cx,
        &catalog.iter().map(String::as_str).collect::<Vec<_>>(),
        "Writer 00",
    );
    cx.update_window(desk.window, |_, window, cx| {
        desk.shell.read(cx).models().update(cx, |models, cx| {
            models.open_for_purpose(sovra_core::files::ModelPurpose::Images, window, cx);
        });
    })
    .unwrap();
    let chip = readout::chat_model_chip_label("Writer 00");
    let search = "Search chat models";
    let open = desk.press(cx, "Button", &chip);
    assert!(
        found(&open, "TextInput", search).is_some(),
        "{}",
        names(&open)
    );
    assert!(found(&open, "ScrollView", "Chat model choices").is_some());
    assert_eq!(
        found(&open, "Button", "Writer 00").unwrap()["checked"],
        true
    );
    assert!(!has(&open, "Button", "Writer 64"));
    let more = desk.press(cx, "Button", readout::SHOW_MORE_MODELS);
    assert!(has(&more, "Button", "Writer 59"));
    desk.fill(cx, search, "  oLLaMa ");
    let provider = desk.look(cx);
    assert!(found(&provider, "Button", "Writer 00").is_some());
    assert!(!has(&provider, "Button", "Writer 59"));
    desk.fill(cx, search, "unknown");
    let empty = desk.look(cx);
    assert!(has(&empty, "Note", "No matching models. Try another name."));
    let group = found(&empty, "RadioGroup", readout::CHAT_MODELS).unwrap();
    assert!(
        elements(&empty)
            .iter()
            .all(|row| row["role"] != "Button" || !center_in(group, row)),
        "{}",
        names(&empty)
    );
    desk.press(cx, "Button", readout::CANCEL_MODEL_CHANGE);
    assert_eq!(desk.activated(), [] as [ModelKey; 0]);
    let reopened = desk.press(cx, "Button", &chip);
    assert!(found(&reopened, "Button", "Writer 00").is_some());
    desk.fill(cx, search, "wRitER 64");
    let filtered = desk.look(cx);
    assert!(found(&filtered, "Button", "Writer 64").is_some());
    assert!(found(&filtered, "Status", "Current model: Writer 00").is_some());
    assert!(!has(&filtered, "Button", readout::SHOW_MORE_MODELS));
    desk.press(cx, "Button", "Writer 64");
    assert_eq!(
        desk.activated(),
        [ModelKey {
            connection_id: "local".into(),
            model_id: "Writer 64".into(),
        }]
    );
}

/// A phone changes the chat model, and a Code project's model, by pressing the
/// name the computer offers. Backing out leaves the model as it was.
#[gpui_kit::test]
fn a_phone_changes_the_chat_and_code_model_by_pressing_its_name(cx: &mut TestAppContext) {
    let mut desk = Desk::open(cx, 1280., 820.);
    desk.offer_models(cx, &["Garden writer"], "Garden writer");
    let closed = desk.look(cx);
    assert!(
        has(
            &closed,
            "Button",
            &readout::chat_model_chip_label("Garden writer")
        ),
        "{}",
        names(&closed)
    );
    let only = desk.press(
        cx,
        "Button",
        &readout::chat_model_chip_label("Garden writer"),
    );
    assert!(
        has(&only, "RadioGroup", readout::CHAT_MODELS),
        "{}",
        names(&only)
    );
    assert!(
        has(&only, "Note", readout::NO_OTHER_MODELS),
        "{}",
        names(&only)
    );
    assert!(has(&only, "Button", "Garden writer"), "{}", names(&only));
    assert!(
        elements(&only)
            .iter()
            .all(|element| element["label"] != "Search..."),
        "{}",
        names(&only)
    );
    let _ = desk.activated();
    let backed = desk.press(cx, "Button", readout::CANCEL_MODEL_CHANGE);
    assert!(
        has(
            &backed,
            "Button",
            &readout::chat_model_chip_label("Garden writer")
        ),
        "{}",
        names(&backed)
    );
    assert!(
        !has(&backed, "RadioGroup", readout::CHAT_MODELS),
        "{}",
        names(&backed)
    );
    assert_eq!(desk.activated(), [] as [ModelKey; 0]);

    desk.offer_models(
        cx,
        &["Garden writer", "Field notes", "Kitchen helper"],
        "Garden writer",
    );
    let choices = desk.press(
        cx,
        "Button",
        &readout::chat_model_chip_label("Garden writer"),
    );
    assert!(has(&choices, "RadioGroup", readout::CHAT_MODELS));
    for name in ["Garden writer", "Field notes", "Kitchen helper"] {
        assert!(has(&choices, "Button", name), "{name}: {}", names(&choices));
    }
    assert!(
        !has(&choices, "Note", readout::NO_OTHER_MODELS),
        "{}",
        names(&choices)
    );
    let chosen = desk.press(cx, "Button", "Field notes");
    assert!(
        has(
            &chosen,
            "Button",
            &readout::chat_model_chip_label("Garden writer")
        ),
        "the name changes when the computer confirms, not when the press lands: {}",
        names(&chosen)
    );
    let field = ModelKey {
        connection_id: "local".into(),
        model_id: "Field notes".into(),
    };
    assert!(
        desk.activated().contains(&field),
        "pressing Field notes switches the chat to that model"
    );
    desk.events
        .send_blocking(Event::Models(ModelEvent::PreferencesChanged(
            ModelPreferences {
                active: Some(field),
                ..ModelPreferences::default()
            },
        )))
        .expect("the shell receives the new chat model");
    settle(cx);
    let chatting = desk.look(cx);
    assert!(
        has(
            &chatting,
            "Button",
            &readout::chat_model_chip_label("Field notes")
        ),
        "{}",
        names(&chatting)
    );

    desk.load(
        cx,
        &[project(
            "garden",
            "Garden site",
            "/Users/sam/Projects/garden-site",
        )],
    );
    // Loading a project does not leave Chat. The phone reaches Code the way the
    // other observations do: the Code tab, with the project already open.
    cx.update_window(desk.window, |_, window, cx| {
        desk.shell.update(cx, |shell, cx| {
            shell.select_tab(sovra_core::NavTab::Code, cx);
        });
        window.render_frame(cx);
    })
    .expect("the window is open");
    settle(cx);
    // Opening the project fills its pickers, and the first fill asks to save that
    // choice. Until the computer answers, the model button stays disabled.
    acknowledge_session_setup(&mut desk, cx);
    let more_name = more_button(&desk.look(cx));
    let more = desk.press(cx, "Button", &more_name);
    assert!(
        has(
            &more,
            "ComboBox",
            &readout::setting_label(
                readout::SETTING_MODEL,
                &sovra_core::code::more::same_as_chat(Some("Field Notes"))
            )
        ),
        "{}",
        names(&more)
    );
    let code_choices = desk.press(cx, "Button", readout::CHANGE_CODE_MODEL);
    assert!(
        has(&code_choices, "RadioGroup", readout::CODE_MODELS),
        "{}",
        names(&code_choices)
    );
    for name in [
        "Same as chat (Field Notes)",
        "Garden Writer",
        "Field Notes",
        "Kitchen Helper",
    ] {
        assert!(
            has(&code_choices, "Button", name),
            "{name}: {}",
            names(&code_choices)
        );
    }
    assert!(
        elements(&code_choices)
            .iter()
            .all(|element| element["label"] != "Search..."),
        "{}",
        names(&code_choices)
    );
    let _ = desk.sent();
    let picked = desk.press(cx, "Button", "Kitchen Helper");
    let kitchen = ModelKey {
        connection_id: "local".into(),
        model_id: "Kitchen helper".into(),
    };
    assert!(desk.sent().contains(&CodeCommand::SetModel {
        session_id: "garden".into(),
        model: Some(kitchen.clone()),
    }));
    desk.code(
        cx,
        CodeEvent::ModelChanged {
            session_id: "garden".into(),
            model: Some(kitchen),
        },
    );
    // The list closes on the press, before the computer confirms. More stays open,
    // so the setting says the new name once the computer does.
    assert!(
        !has(&picked, "RadioGroup", readout::CODE_MODELS),
        "{}",
        names(&picked)
    );
    let confirmed = desk.look(cx);
    assert!(
        has(
            &confirmed,
            "ComboBox",
            &readout::setting_label(readout::SETTING_MODEL, "Kitchen Helper")
        ),
        "{}",
        names(&confirmed)
    );
    let _ = desk.sent();
    let reopened = desk.press(cx, "Button", readout::CHANGE_CODE_MODEL);
    assert!(has(&reopened, "RadioGroup", readout::CODE_MODELS));
    let left = desk.press(cx, "Button", readout::CANCEL_MODEL_CHANGE);
    assert!(
        !has(&left, "RadioGroup", readout::CODE_MODELS),
        "{}",
        names(&left)
    );
    assert!(
        has(
            &left,
            "ComboBox",
            &readout::setting_label(readout::SETTING_MODEL, "Kitchen Helper")
        ),
        "{}",
        names(&left)
    );
    assert!(
        !desk
            .sent()
            .iter()
            .any(|command| matches!(command, CodeCommand::SetModel { .. }))
    );
}

/// A copy of the garden project whose work is ready to be brought in, in a window tall
/// enough for the whole question before a starting point.
fn ready_copy(cx: &mut TestAppContext) -> Desk {
    let mut desk = Desk::open(cx, 1280., 1600.);
    cx.update_window(desk.window, |_, window, cx| {
        desk.shell.update(cx, |shell, cx| {
            shell.select_tab(sovra_core::NavTab::Code, cx);
        });
        window.render_frame(cx);
    })
    .expect("the window is open");
    settle(cx);
    let garden = project("garden", "Garden site", "/Users/sam/Projects/garden-site");
    let copy = CodeSessionSummary {
        number: Some(3),
        worktree_root: Some("/Users/sam/Projects/garden-copy".into()),
        project: Some(garden.folder.clone()),
        ..project(
            "photos",
            "Add a photo page",
            "/Users/sam/Projects/garden-copy",
        )
    };
    desk.load(cx, &[copy, garden]);
    desk
}

/// A file with something like a password in it goes into the project only after a yes at
/// the computer. A phone that controls the window is told so, whether it presses the
/// offer or the yes of a question that is open there already.
#[gpui_kit::test]
fn a_phone_cannot_bring_in_or_save_a_file_with_a_password_in_it(cx: &mut TestAppContext) {
    use sovra_core::code::bring_in::{Blocked, PASSWORD_AT_THE_COMPUTER};
    let secret = vec!["config.js".to_owned()];
    for (blocked, offer, yes, control, sent) in [
        (
            Blocked::Secret {
                files: secret.clone(),
            },
            "Bring in the work of Add a photo page anyway",
            "Bring in the work of Add a photo page, with the files named above",
            "code-bring-anyway",
            CodeCommand::BringIn {
                session_id: "photos".into(),
                include: secret.clone(),
            },
        ),
        (
            Blocked::Unsaved {
                files: secret.clone(),
                secret: secret.clone(),
            },
            "Save the project's unsaved changes so the work of Add a photo page can be brought in",
            "Save these changes in the project, for Add a photo page",
            "code-save-project",
            CodeCommand::SaveProjectChanges {
                session_id: "photos".into(),
                files: secret.clone(),
                secret,
            },
        ),
    ] {
        let mut desk = ready_copy(cx);
        desk.code(
            cx,
            CodeEvent::NotBroughtIn {
                session_id: "photos".into(),
                blocked,
            },
        );
        let _ = desk.sent();
        assert_eq!(desk.refused(cx, "Button", offer), PASSWORD_AT_THE_COMPUTER);
        // The person opened the question at the computer. The phone cannot answer it.
        desk.here(cx, &format!("{control}-open-photos"));
        assert_eq!(desk.refused(cx, "Button", yes), PASSWORD_AT_THE_COMPUTER);
        assert_eq!(desk.sent(), Vec::<CodeCommand>::new());
        desk.here(cx, &format!("{control}-confirm-open-photos"));
        assert_eq!(desk.sent(), [sent]);
    }

    // Changes without one can still be saved from the phone, after the same question.
    let mut desk = ready_copy(cx);
    desk.code(
        cx,
        CodeEvent::NotBroughtIn {
            session_id: "photos".into(),
            blocked: Blocked::Unsaved {
                files: vec!["README.md".into()],
                secret: Vec::new(),
            },
        },
    );
    let _ = desk.sent();
    desk.press(
        cx,
        "Button",
        "Save the project's unsaved changes so the work of Add a photo page can be brought in",
    );
    desk.press(
        cx,
        "Button",
        "Save these changes in the project, for Add a photo page",
    );
    assert!(matches!(
        desk.sent().as_slice(),
        [CodeCommand::SaveProjectChanges { secret, .. }] if secret.is_empty()
    ));
}

/// The first saved state of a folder is the computer's to give too, with its ticks for
/// files that hold something like a password. The question stays open there.
#[gpui_kit::test]
fn a_phone_cannot_save_a_starting_point_or_tick_a_file_into_it(cx: &mut TestAppContext) {
    use sovra_core::code::{
        AgentStart,
        bring_in::PASSWORD_AT_THE_COMPUTER,
        starting_point::{Agreed, SAVE_AT_THE_COMPUTER, StartingPoint, question},
    };
    let start = |starting_point| AgentStart {
        name: None,
        create_folder: false,
        feature: None,
        folder: "/Users/sam/Projects/garden-site".into(),
        prompt: "Add a photo page".into(),
        engine: None,
        mode: PermissionMode::Manual,
        own_copy: true,
        starting_point,
        surface: sovra_core::code::Surface::Transcript,
        engine_model: None,
    };
    let mut desk = ready_copy(cx);
    desk.code(
        cx,
        CodeEvent::StartingPointNeeded {
            start: start(StartingPoint::Ask),
            files: 12,
            private: 0,
            secret: vec!["config.js".into()],
        },
    );
    let _ = desk.sent();
    assert_eq!(
        desk.refused(cx, "CheckBox", "Include config.js anyway"),
        PASSWORD_AT_THE_COMPUTER
    );
    assert_eq!(
        desk.refused(cx, "Button", "Save a starting point"),
        SAVE_AT_THE_COMPUTER
    );
    assert_eq!(desk.sent(), Vec::<CodeCommand>::new());
    let open = desk.look(cx);
    assert!(
        has(&open, "Heading", &question(12)),
        "the question is still open, without the file: {}",
        names(&open)
    );
    desk.here(cx, "code-new-agent-answer-save");
    assert_eq!(
        desk.sent(),
        [CodeCommand::StartAgent(start(StartingPoint::Save(
            Agreed {
                left_out: vec!["config.js".into()],
                included: Vec::new(),
            }
        )))]
    );
}
