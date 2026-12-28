//! The agent (`ReAct`) loop's rules and its live, plain-words progress log.
//!
//! An agent here is a model in a loop: it reasons, calls a tool, reads the
//! result, and repeats until it can answer. Running that loop is the adapter's
//! job (`sovra-adk`); this module owns the pure parts:
//!
//! - **Limits** every loop runs under: a step cap, a circuit breaker for a tool
//!   that keeps failing, and a guard against calling the same tool with the same
//!   arguments over and over (the most common way agents loop forever).
//! - **[`WorkActivity`]**, the AG-UI `ACTIVITY_SNAPSHOT` payload
//!   (`activityType: "sovra.work"`) that shows the person what is happening while
//!   it happens: each step in plain words, which helpers are working side by side,
//!   and how long each step took. Arguments are summarised, never dumped.
//!
//! Reasoning and sources: `docs/agent-loop.md`.

use std::collections::{HashMap, VecDeque};
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Most model calls the top-level agent makes in one turn. A turn that needs
/// more is stopped with [`STEP_LIMIT_MESSAGE`] instead of running up the bill.
pub const PARENT_MAX_STEPS: u32 = 25;
/// Most model calls one specialist helper makes for one request.
pub const HELPER_MAX_STEPS: u32 = 25;
/// Most model calls one team member makes for one reply; members mostly talk.
pub const MEMBER_MAX_STEPS: u32 = 10;
/// Consecutive failures after which a tool is switched off for the rest of the
/// turn, so a broken connection cannot eat every remaining step.
pub const CIRCUIT_BREAKER_FAILURES: u32 = 3;
/// Identical calls (same tool, same arguments) allowed in one invocation.
/// The next identical call is refused with [`REPEATED_CALL_MESSAGE`].
pub const REPEAT_LIMIT: u32 = 3;
/// Steps kept in a snapshot; older finished ones are counted, not kept, so a long
/// turn never grows the event (or the saved chat) without bound.
pub const MAX_SHOWN_STEPS: usize = 60;
/// Longest step label, in characters.
const MAX_LABEL_CHARS: usize = 72;
/// Longest quoted argument inside a label, in characters.
const MAX_QUOTE_CHARS: usize = 48;
/// Invocations the repeat guard remembers at once (concurrent chats, helpers).
const REMEMBERED_INVOCATIONS: usize = 16;

/// Told to the model when it repeats itself, so it changes course instead.
pub const REPEATED_CALL_MESSAGE: &str = "You already made this exact call several times in this task and got the same result. Do not call it again with the same arguments: use the earlier result, change the arguments, try a different tool, or answer with what you have.";

/// Shown to the person when a turn hits [`PARENT_MAX_STEPS`].
pub const STEP_LIMIT_MESSAGE: &str = "I stopped after many steps so this wouldn't run on forever (and use up your AI credit). Ask me to carry on, or narrow the question, and I'll pick it up from here.";

/// Asked of the model, once, when a turn did work but ended without a word to the
/// person, so they are never left reading tool cards with no idea what happened.
pub const WRAP_UP_PROMPT: &str = "You finished working but did not tell me anything. Do not call any tools now. In plain, friendly words, say in two or three sentences what you did and whether it worked, then list the next things I can do or ask you, one short line each.";

/// Follows one turn to tell whether it ended with something said to the person after
/// its last tool step. Text written before the tools ran does not count: the person
/// needs to hear how the work went.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ClosingReply {
    used_tools: bool,
    spoke_after_tools: bool,
    /// Whether anything was said in this turn.
    spoke: bool,
    /// The line breaks after the last word.
    line_breaks: usize,
}

impl ClosingReply {
    /// A tool was called or answered.
    pub fn tool_step(&mut self) {
        self.used_tools = true;
        self.spoke_after_tools = false;
    }

    /// The model wrote reply text.
    pub fn text(&mut self, text: &str) {
        let after = &text[text.trim_end().len()..];
        let line_breaks = after.matches('\n').count();
        if text.trim().is_empty() {
            self.line_breaks += line_breaks;
        } else {
            self.spoke = true;
            self.spoke_after_tools = true;
            self.line_breaks = line_breaks;
        }
    }

    /// What belongs in front of `text`, the next words of the reply. The words before a
    /// tool step and the words after it are paragraphs of their own, and a model that
    /// begins anew after the step does not write the break between them.
    pub fn break_before(&self, text: &str) -> &'static str {
        if !self.spoke || !self.needs_wrap_up() || text.trim().is_empty() {
            return "";
        }
        let before = &text[..text.len() - text.trim_start().len()];
        match self.line_breaks + before.matches('\n').count() {
            0 => "\n\n",
            1 => "\n",
            _ => "",
        }
    }

    /// True when the turn used tools and then stopped without telling the person
    /// anything, so it should be asked for [`WRAP_UP_PROMPT`].
    pub fn needs_wrap_up(&self) -> bool {
        self.used_tools && !self.spoke_after_tools
    }
}

/// True when an agent error is the loop's step cap rather than a real failure.
pub fn is_step_limit_error(message: &str) -> bool {
    message.contains("Max iterations")
}

/// What the steps say that plan, make and change a workflow. A saved chat is
/// read by them: see [`WorkActivity::planned_or_built_a_workflow`].
const PLANNING_A_WORKFLOW: &str = "Planning a workflow";
const STARTING_A_WORKFLOW: &str = "Starting a workflow called";
const CHANGING_A_WORKFLOW: &str = "Changing a workflow";
/// The same for those that only look at workflows, on the way to that.
const LOOKING_AT_WORKFLOWS: [&str; 3] = [
    "Looking at your workflows",
    "Checking what a workflow can do",
    "Reading a workflow",
];

/// What kind of thing a step does; picks the icon and the verb.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepKind {
    Search,
    Read,
    Write,
    Save,
    Run,
    Remember,
    Message,
    Plan,
    /// Handing part of the job to a specialist helper.
    Ask,
    Other,
}

/// Where a step (or helper) is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepState {
    Running,
    Done,
    Failed,
}

/// One action in the loop: a tool call, or a request to a helper.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkStep {
    /// The tool call id; unique within the turn.
    pub id: String,
    /// The helper doing it; empty for Sovra itself.
    #[serde(default)]
    pub helper: String,
    /// For an [`StepKind::Ask`] step, the helper lane it opened.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    pub kind: StepKind,
    /// Plain words: "Searching the web for “soup recipes”".
    pub label: String,
    pub state: StepState,
    /// Milliseconds from the start of the turn.
    pub started_ms: u64,
    #[serde(default)]
    pub finished_ms: Option<u64>,
}

impl WorkStep {
    /// Whether it plans, makes or changes a workflow.
    fn plans_or_builds_a_workflow(&self) -> bool {
        match self.kind {
            StepKind::Plan => self.label == PLANNING_A_WORKFLOW,
            StepKind::Write => {
                self.label == CHANGING_A_WORKFLOW || self.label.starts_with(STARTING_A_WORKFLOW)
            }
            StepKind::Search
            | StepKind::Read
            | StepKind::Save
            | StepKind::Run
            | StepKind::Remember
            | StepKind::Message
            | StepKind::Ask
            | StepKind::Other => false,
        }
    }

    /// Whether the turn ended in the middle of it. It may have done its work or not, and nobody
    /// can say which.
    pub fn was_cut_off(&self) -> bool {
        self.state == StepState::Failed && self.finished_ms.is_none()
    }

    /// How long the step took, once it finished.
    pub fn duration_ms(&self) -> Option<u64> {
        self.finished_ms
            .map(|end| end.saturating_sub(self.started_ms))
    }
}

/// A specialist helper working on part of the turn; helpers run side by side.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkHelper {
    pub id: String,
    pub name: String,
    pub state: StepState,
    /// What it was asked, in a few words, so two lanes for the same helper
    /// can be told apart ("Louvre opening hours" / "British Museum hours").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    /// What it is doing right now, in plain words.
    #[serde(default)]
    pub doing: Option<String>,
    /// Steps it has taken so far.
    #[serde(default)]
    pub steps: u32,
}

/// The live work log for one turn (`activityType: "sovra.work"`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct WorkActivity {
    /// One plain sentence: what is happening now, or how it ended.
    pub status: String,
    pub steps: Vec<WorkStep>,
    pub helpers: Vec<WorkHelper>,
    pub finished: bool,
    /// Whether the turn ended early (failure or step limit).
    #[serde(default)]
    pub stopped: bool,
    /// Finished steps dropped from `steps` to keep the snapshot small.
    #[serde(default)]
    pub hidden_steps: u32,
    /// Those of `hidden_steps` that did not work.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub hidden_failed: u32,
    /// Milliseconds from the start of the turn to the latest change.
    #[serde(default)]
    pub elapsed_ms: u64,
    /// Calls that were turned down with the way to put them right. Their steps
    /// still run: the model is expected to call again, and what is written in
    /// red while it does looks like a fault. Kept only while the turn runs.
    #[serde(skip)]
    pub mending: Vec<Mending>,
}

/// A call that was turned down and is expected to be made again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mending {
    /// Its step.
    id: String,
    tool: String,
    helper: String,
    at_ms: u64,
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde hands a field to this by reference"
)]
fn is_zero(count: &u32) -> bool {
    *count == 0
}

/// A tool call the loop just made, as the adapter saw it.
#[derive(Debug, Clone, Copy)]
pub struct StepCall<'a> {
    pub id: &'a str,
    /// The helper lane making the call (the id of the request that asked it);
    /// empty for Sovra itself.
    pub helper: &'a str,
    /// How to show that helper; ignored when `helper` is empty.
    pub helper_name: &'a str,
    pub tool: &'a str,
    pub args: &'a Value,
    /// Set when the call hands work to a specialist helper: its display name.
    pub asks_helper: Option<&'a str>,
    /// The tool's own title, when it came with one (a plugin's or a connected
    /// service's tool): shown instead of its machine name.
    pub title: Option<&'a str>,
    pub at_ms: u64,
}

impl WorkActivity {
    /// Records a new step. Repeated reports of the same call id are ignored, so
    /// adapters may report from both streamed and final events.
    pub fn start(&mut self, call: StepCall<'_>) {
        // A later copy of the same call, including one that arrives a moment
        // later, must not move the clock. Otherwise the duplicate looks new.
        if self.steps.iter().any(|step| step.id == call.id) {
            return;
        }
        self.elapsed_ms = self.elapsed_ms.max(call.at_ms);
        // The same tool again goes on with the step that was turned down.
        let before = self
            .mending
            .iter()
            .position(|mending| mending.tool == call.tool && mending.helper == call.helper)
            .map(|index| self.mending.remove(index).id);
        let (kind, label, target) = if let Some(name) = call.asks_helper {
            // One lane per request, not per helper: the same helper asked two
            // things at once shows as two lanes working side by side.
            let lane = self.helper_mut(call.id, name);
            lane.state = StepState::Running;
            lane.doing = Some("Getting started".to_owned());
            lane.task = quoted_arg(call.args, ASK_KEYS).map(|task| clip_to(&task, MAX_TASK_CHARS));
            (
                StepKind::Ask,
                ask_label(name, call.args),
                Some(call.id.to_owned()),
            )
        } else if let Some(title) = call.title.filter(|title| !title.trim().is_empty()) {
            (StepKind::Other, clip(title.trim()), None)
        } else {
            let (kind, label) = describe_step(call.tool, call.args);
            (kind, label, None)
        };
        if !call.helper.is_empty() {
            let name = if call.helper_name.is_empty() {
                call.helper
            } else {
                call.helper_name
            };
            let lane = self.helper_mut(call.helper, name);
            lane.state = StepState::Running;
            lane.steps = lane.steps.saturating_add(1);
            lane.doing = Some(label.clone());
        }
        let goes_on = before.and_then(|id| self.steps.iter_mut().find(|step| step.id == id));
        if let Some(step) = goes_on {
            call.id.clone_into(&mut step.id);
            step.label = label;
            self.refresh_status();
            return;
        }
        self.steps.push(WorkStep {
            id: call.id.to_owned(),
            helper: call.helper.to_owned(),
            target,
            kind,
            label,
            state: StepState::Running,
            started_ms: call.at_ms,
            finished_ms: None,
        });
        self.trim();
        self.refresh_status();
    }

    /// The call of a step was turned down, and the model was told how to put it
    /// right. The step goes on with the next call of the same `tool`. When the
    /// turn ends without one that worked, it did not work.
    pub fn turned_down(&mut self, id: &str, tool: &str, at_ms: u64) {
        let step = self.running().find(|step| step.id == id);
        let Some(helper) = step.map(|step| step.helper.clone()) else {
            return;
        };
        self.elapsed_ms = self.elapsed_ms.max(at_ms);
        self.mending.push(Mending {
            id: id.to_owned(),
            tool: tool.to_owned(),
            helper,
            at_ms,
        });
        self.refresh_status();
    }

    /// Marks a step finished. Unknown or already-finished ids are ignored.
    pub fn finish_step(&mut self, id: &str, ok: bool, at_ms: u64) {
        let Some(index) = self
            .steps
            .iter()
            .position(|step| step.id == id && step.state == StepState::Running)
        else {
            return;
        };
        self.elapsed_ms = self.elapsed_ms.max(at_ms);
        let step = &mut self.steps[index];
        step.state = settled(ok);
        step.finished_ms = Some(at_ms);
        let (target, helper_id) = (step.target.clone(), step.helper.clone());
        if let Some(target) = target
            && let Some(lane) = self.helpers.iter_mut().find(|lane| lane.id == target)
        {
            lane.state = settled(ok);
            lane.doing = None;
        }
        if !helper_id.is_empty() {
            let doing = self
                .steps
                .iter()
                .rev()
                .find(|step| step.helper == helper_id && step.state == StepState::Running)
                .map(|step| step.label.clone());
            if let Some(lane) = self.helpers.iter_mut().find(|lane| lane.id == helper_id) {
                lane.doing = doing;
            }
        }
        self.refresh_status();
    }

    /// Ends the log. Anything still running is settled: done when the turn
    /// succeeded, cut off when it stopped early.
    pub fn finish(&mut self, ok: bool, at_ms: u64) {
        self.elapsed_ms = self.elapsed_ms.max(at_ms);
        for mending in std::mem::take(&mut self.mending) {
            self.finish_step(&mending.id, false, mending.at_ms);
        }
        for step in &mut self.steps {
            if step.state == StepState::Running {
                step.state = settled(ok);
                // Without an end it reads as cut off: see `WorkStep::was_cut_off`.
                step.finished_ms = ok.then_some(at_ms);
            }
        }
        for lane in &mut self.helpers {
            if lane.state == StepState::Running {
                lane.state = settled(ok);
            }
            lane.doing = None;
        }
        self.finished = true;
        self.stopped = !ok;
        self.status = self.summary();
    }

    /// Ends a log whose turn is over and will send no more, at its latest change.
    pub fn cut_off(&mut self) {
        self.finish(false, self.elapsed_ms);
    }

    /// Steps running right now; more than one means work is happening in parallel.
    pub fn running(&self) -> impl Iterator<Item = &WorkStep> {
        self.steps
            .iter()
            .filter(|step| step.state == StepState::Running)
    }

    /// All steps taken, including ones trimmed from the snapshot.
    pub fn total_steps(&self) -> u32 {
        self.hidden_steps
            .saturating_add(u32::try_from(self.steps.len()).unwrap_or(u32::MAX))
    }

    /// Whether a plan for a workflow was noted, or a workflow made or changed.
    /// A step that was turned down did neither.
    pub fn planned_or_built_a_workflow(&self) -> bool {
        self.steps
            .iter()
            .any(|step| step.state == StepState::Done && step.plans_or_builds_a_workflow())
    }

    /// Whether all it does is look at, plan, make or change workflows, and that
    /// goes well. The plan and the picture of the workflow show it step by step, so a
    /// chat has no need of a log beside them. What was stopped, cut off or not put
    /// right in the end is to be seen in the log all the same.
    pub fn only_about_a_workflow(&self) -> bool {
        let steps = &self.steps;
        let about = |step: &WorkStep| {
            step.plans_or_builds_a_workflow()
                || (step.kind == StepKind::Read && LOOKING_AT_WORKFLOWS.contains(&&*step.label))
        };
        if self.hidden_steps > 0
            || !self.helpers.is_empty()
            || steps.is_empty()
            || !steps.iter().all(about)
        {
            return false;
        }
        if !self.finished {
            return true;
        }
        let last = |state| steps.iter().rposition(|step| step.state == state);
        let made = steps
            .iter()
            .rposition(|step| step.state == StepState::Done && step.plans_or_builds_a_workflow());
        !self.stopped && self.cut_off_steps() == 0 && last(StepState::Failed) <= made
    }

    /// The steps that did not work, including ones trimmed from the snapshot.
    pub fn failed_steps(&self) -> u32 {
        let failed = |step: &&WorkStep| step.state == StepState::Failed && !step.was_cut_off();
        let shown = self.steps.iter().filter(failed).count();
        self.hidden_failed
            .saturating_add(u32::try_from(shown).unwrap_or(u32::MAX))
    }

    /// The steps the turn ended in the middle of.
    pub fn cut_off_steps(&self) -> u32 {
        let cut_off = self.steps.iter().filter(|step| step.was_cut_off()).count();
        u32::try_from(cut_off).unwrap_or(u32::MAX)
    }

    /// "Worked through 4 steps with 2 helpers in 12s · 1 didn’t work" — the closed log's
    /// title. A step that did not work, or was not finished, is never one of those worked
    /// through.
    pub fn summary(&self) -> String {
        let (failed, cut_off) = (self.failed_steps(), self.cut_off_steps());
        let tried = failed.saturating_add(cut_off);
        let worked = self.total_steps().saturating_sub(tried);
        let (verb, steps) = match (self.stopped, worked) {
            (true, 0) if tried > 0 => ("Stopped after trying", tried),
            (true, _) => ("Stopped after", worked),
            (false, 0) if tried > 0 => ("Tried", tried),
            (false, _) => ("Worked through", worked),
        };
        let noun = if steps == 1 { "step" } else { "steps" };
        let mut text = format!("{verb} {steps} {noun}");
        match self.helpers.len() {
            0 => {}
            1 => text.push_str(" with 1 helper"),
            many => {
                let _ = write!(text, " with {many} helpers");
            }
        }
        if self.elapsed_ms >= 1_000 {
            text.push_str(" in ");
            text.push_str(&format_duration(self.elapsed_ms));
        }
        if failed > 0 {
            let _ = write!(text, " · {failed} didn’t work");
        }
        if cut_off > 0 {
            let _ = write!(text, " · {cut_off} not finished");
        }
        text
    }

    fn helper_mut(&mut self, id: &str, name: &str) -> &mut WorkHelper {
        let index = if let Some(index) = self.helpers.iter().position(|lane| lane.id == id) {
            index
        } else {
            self.helpers.push(WorkHelper {
                id: id.to_owned(),
                name: name.to_owned(),
                state: StepState::Running,
                task: None,
                doing: None,
                steps: 0,
            });
            self.helpers.len() - 1
        };
        &mut self.helpers[index]
    }

    fn trim(&mut self) {
        while self.steps.len() > MAX_SHOWN_STEPS {
            let Some(index) = self
                .steps
                .iter()
                .position(|step| step.state != StepState::Running)
            else {
                return;
            };
            let step = self.steps.remove(index);
            self.hidden_steps = self.hidden_steps.saturating_add(1);
            if step.state == StepState::Failed {
                self.hidden_failed = self.hidden_failed.saturating_add(1);
            }
        }
    }

    fn refresh_status(&mut self) {
        // One that waits to be put right is not work under way beside another.
        let waits = |step: &WorkStep| self.mending.iter().any(|mending| mending.id == step.id);
        let mut running: Vec<&WorkStep> = self.running().filter(|step| !waits(step)).collect();
        if running.is_empty() {
            running.extend(self.running().last());
        }
        self.status = match running.as_slice() {
            [] => "Working out what to do next…".to_owned(),
            [only] => trailing_ellipsis(&only.label),
            [.., latest] => format!(
                "Doing {} things at once — {}",
                running.len(),
                trailing_ellipsis(&latest.label)
            ),
        };
    }
}

/// "Reading x" → "Reading x…", but never "……" after a clipped label.
fn trailing_ellipsis(label: &str) -> String {
    if label.ends_with('…') {
        label.to_owned()
    } else {
        format!("{label}…")
    }
}

fn settled(ok: bool) -> StepState {
    if ok {
        StepState::Done
    } else {
        StepState::Failed
    }
}

/// "1.2s", "45s", "2m 05s".
pub fn format_duration(ms: u64) -> String {
    if ms < 10_000 {
        let tenths = ms / 100;
        format!("{}.{}s", tenths / 10, tenths % 10)
    } else if ms < 60_000 {
        format!("{}s", ms / 1_000)
    } else {
        let seconds = ms / 1_000;
        format!("{}m {:02}s", seconds / 60, seconds % 60)
    }
}

/// "Web Search Specialist" → "Web Search helper": the people using Sovra say
/// "helper", never "agent" or "specialist".
pub fn helper_display_name(specialist_name: &str) -> String {
    let base = ["Specialist", "Agent", "Pipeline", "Helper"]
        .iter()
        .find_map(|suffix| specialist_name.trim().strip_suffix(suffix))
        .unwrap_or(specialist_name)
        .trim();
    if base.is_empty() {
        "Helper".to_owned()
    } else {
        format!("{base} helper")
    }
}

/// Argument names a helper request uses for what it was asked.
const ASK_KEYS: &[&str] = &["request", "task", "query", "prompt"];
/// Longest lane task, in characters.
const MAX_TASK_CHARS: usize = 40;

fn ask_label(helper: &str, args: &Value) -> String {
    let prefix = format!("Asking the {helper} about");
    // Clip the quote, not the sentence, so the closing quote mark survives.
    let room = MAX_LABEL_CHARS.saturating_sub(prefix.chars().count() + 3);
    match quoted_arg(args, ASK_KEYS) {
        Some(quote) if room >= 8 => format!("{prefix} “{}”", clip_to(&quote, room)),
        Some(_) | None => clip(&format!("Asking the {helper}")),
    }
}

/// Plain words for a tool call. Known tools get a sentence; anything else (an
/// MCP server's tool, a new integration) gets its name made readable, so a new
/// tool is never shown as raw JSON.
pub fn describe_step(tool: &str, args: &Value) -> (StepKind, String) {
    let quote = |keys: &[&str]| quoted_arg(args, keys);
    let with = |text: &str, keys: &[&str]| match quote(keys) {
        Some(q) => format!("{text} “{q}”"),
        None => text.to_owned(),
    };
    let (kind, label) = match tool {
        "web_search" => (
            StepKind::Search,
            with("Searching the web for", &["queries", "query", "q"]),
        ),
        "read_web_page" => (StepKind::Read, with("Reading", &["url", "address"])),
        crate::chrome_helper::CHROME_HELPER_ID => chrome_step(args),
        "search_saved_details" | "query_file_knowledge" | "read_file_knowledge_evidence" => (
            StepKind::Remember,
            with(
                "Checking what I remember about",
                &["query", "q", "question"],
            ),
        ),
        "search_indexed_files" | "query_indexed_files" | "byte_search" | "search_attachments" => (
            StepKind::Search,
            with("Searching your files for", &["query", "q", "pattern"]),
        ),
        "read_indexed_file"
        | "read_private_file"
        | "read_attachment"
        | "read_file_history"
        | "inspect_file_history"
        | "read_drive_file" => (
            StepKind::Read,
            with("Reading", &["file_name", "path", "name", "title"]),
        ),
        "overview_file_knowledge" => (
            StepKind::Read,
            "Looking at what's in your folders".to_owned(),
        ),
        "list_file_findings" => (
            StepKind::Search,
            with(
                "Looking through what Sovra found for",
                &["contains", "kind"],
            ),
        ),
        "list_attachments" | "list_indexed_folders" => {
            (StepKind::Read, "Looking through your files".to_owned())
        }
        "search_email" => (
            StepKind::Search,
            with("Searching your email for", &["query", "q"]),
        ),
        "read_email" => (StepKind::Read, "Reading an email".to_owned()),
        "draft_email" => (
            StepKind::Write,
            with("Drafting an email to", &["to", "recipient"]),
        ),
        "search_drive_files" => (
            StepKind::Search,
            with("Searching Drive for", &["query", "q"]),
        ),
        "search_contacts" | "find_people" => (
            StepKind::Search,
            with("Looking up", &["query", "name", "q"]),
        ),
        "list_calendar_events" => (StepKind::Read, "Checking your calendar".to_owned()),
        "add_calendar_event" => (
            StepKind::Write,
            with("Adding to your calendar:", &["title", "summary"]),
        ),
        "list_todos" => (StepKind::Read, "Checking your to-do list".to_owned()),
        "add_todo" => (StepKind::Write, with("Adding a to-do:", &["title", "text"])),
        "save_artifact" => (StepKind::Save, with("Saving", &["title"])),
        "deploy_artifact" => (StepKind::Run, "Starting your website".to_owned()),
        "research_screen" => (
            StepKind::Search,
            "Looking at good designs on the web".to_owned(),
        ),
        "ask_about_screen" => (
            StepKind::Plan,
            "Preparing a few questions for you".to_owned(),
        ),
        "build_screen" => (StepKind::Write, with("Designing", &["title"])),
        "change_screen" => (StepKind::Write, "Changing your screen".to_owned()),
        "read_screen" => (StepKind::Read, "Looking at your screen".to_owned()),
        "workflow_list" => (StepKind::Read, LOOKING_AT_WORKFLOWS[0].to_owned()),
        "workflow_actions" => (StepKind::Read, LOOKING_AT_WORKFLOWS[1].to_owned()),
        "workflow_read" => (StepKind::Read, LOOKING_AT_WORKFLOWS[2].to_owned()),
        "workflow_plan" => (StepKind::Plan, PLANNING_A_WORKFLOW.to_owned()),
        "workflow_create" => (StepKind::Write, with(STARTING_A_WORKFLOW, &["name"])),
        "workflow_edit" => (StepKind::Write, CHANGING_A_WORKFLOW.to_owned()),
        "run_terminal_command" => (StepKind::Run, with("Running", &["command"])),
        "load_skill" => (
            StepKind::Plan,
            with("Opening the skill", &["name", "skill"]),
        ),
        "create_schedule" | "list_schedules" | "run_schedule_now" => {
            (StepKind::Plan, "Working on your schedules".to_owned())
        }
        "send_text" | "prepare_message" | "send_channel" | "read_recent_messages" => {
            (StepKind::Message, "Working on a message".to_owned())
        }
        "propose_file_knowledge" => (StepKind::Remember, "Noting what your files say".to_owned()),
        "list_recent_chats" => (StepKind::Read, "Looking back at recent chats".to_owned()),
        other => (StepKind::Other, readable_tool_name(other)),
    };
    (kind, clip(&label))
}

/// What the person sees happen in the Chrome window.
fn chrome_step(args: &Value) -> (StepKind, String) {
    let action = args.get("action").and_then(Value::as_str).unwrap_or("");
    let asked = args.get("request").and_then(Value::as_str);
    let address = args
        .get("url")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or_else(|| asked.and_then(crate::chrome_helper::web_address));
    match (action, address) {
        ("open" | "", Some(address)) => (StepKind::Read, format!("Opening {address} in Chrome")),
        ("click", _) => (
            StepKind::Run,
            "Choosing a link or button in Chrome".to_owned(),
        ),
        ("fill", _) => (
            StepKind::Write,
            match quoted_arg(args, &["text"]) {
                Some(text) => format!("Typing “{text}” in Chrome"),
                None => "Typing in Chrome".to_owned(),
            },
        ),
        ("scroll", _) => (StepKind::Read, "Scrolling the page in Chrome".to_owned()),
        ("stop", _) => (StepKind::Other, "Finishing in Chrome".to_owned()),
        _ => (StepKind::Read, "Reading the page in Chrome".to_owned()),
    }
}

/// `render_table` → "Using render table": an unknown tool still reads as words.
fn readable_tool_name(tool: &str) -> String {
    let words: Vec<String> = tool
        .split(['_', '.', '-', '/'])
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect();
    let text = words.join(" ");
    if text.is_empty() {
        "Using a tool".to_owned()
    } else {
        format!("Using {text}")
    }
}

fn quoted_arg(args: &Value, keys: &[&str]) -> Option<String> {
    let object = args.as_object()?;
    let value = keys.iter().find_map(|key| object.get(*key))?;
    let text = match value {
        Value::String(text) => text.clone(),
        Value::Array(items) => items
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(", "),
        Value::Number(number) => number.to_string(),
        Value::Null | Value::Bool(_) | Value::Object(_) => return None,
    };
    let flat = readable_address(&text.split_whitespace().collect::<Vec<_>>().join(" "));
    (!flat.is_empty()).then(|| clip_to(&flat, MAX_QUOTE_CHARS))
}

/// `https://www.louvre.fr/en/visit/` → `louvre.fr/en/visit`: a web address the
/// way people say it. Anything that is not a web address is unchanged.
fn readable_address(text: &str) -> String {
    let Some(rest) = text
        .strip_prefix("https://")
        .or_else(|| text.strip_prefix("http://"))
    else {
        return text.to_owned();
    };
    let rest = rest.strip_prefix("www.").unwrap_or(rest);
    rest.trim_end_matches('/').to_owned()
}

fn clip(text: &str) -> String {
    clip_to(text, MAX_LABEL_CHARS)
}

fn clip_to(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut clipped: String = text.chars().take(max.saturating_sub(1)).collect();
    clipped.truncate(clipped.trim_end().len());
    clipped.push('…');
    clipped
}

/// Counts identical tool calls per invocation so a looping agent is told to
/// change course. Bounded: only the most recent invocations are remembered.
#[derive(Debug, Default)]
pub struct RepeatGuard {
    invocations: VecDeque<(String, HashMap<CallDigest, u32>)>,
}

/// A fingerprint of one call (tool name and arguments). Keeping the arguments
/// themselves held every file a coding task wrote in memory a second time.
type CallDigest = (u64, u64);

impl RepeatGuard {
    /// Records a call; returns `false` when it exceeds [`REPEAT_LIMIT`] and should
    /// be refused with [`REPEATED_CALL_MESSAGE`].
    pub fn allow(&mut self, invocation: &str, tool: &str, args: &Value) -> bool {
        let key = call_digest(tool, args);
        let index =
            if let Some(index) = self.invocations.iter().position(|(id, _)| id == invocation) {
                index
            } else {
                if self.invocations.len() >= REMEMBERED_INVOCATIONS {
                    self.invocations.pop_front();
                }
                self.invocations
                    .push_back((invocation.to_owned(), HashMap::new()));
                self.invocations.len() - 1
            };
        let count = self.invocations[index].1.entry(key).or_insert(0);
        *count = count.saturating_add(1);
        *count <= REPEAT_LIMIT
    }
}

/// Two differently seeded hashes of the call, with object keys taken in sorted
/// order so `{"a":1,"b":2}` and `{"b":2,"a":1}` match. 128 bits make two
/// different calls in one task sharing a fingerprint a non-event.
fn call_digest(tool: &str, args: &Value) -> CallDigest {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let digest = |seed: u8| {
        let mut hasher = DefaultHasher::new();
        seed.hash(&mut hasher);
        tool.hash(&mut hasher);
        hash_canonical(args, &mut hasher);
        hasher.finish()
    };
    (digest(0), digest(1))
}

/// Feeds `value` to `hasher` with a tag per kind and a length per container,
/// so values of different shapes never feed it the same bytes.
fn hash_canonical(value: &Value, hasher: &mut impl std::hash::Hasher) {
    use std::hash::Hash;
    match value {
        Value::Null => 0_u8.hash(hasher),
        Value::Bool(flag) => (1_u8, flag).hash(hasher),
        // As written, so `1` and `1.0` stay different calls.
        Value::Number(number) => (2_u8, number.to_string()).hash(hasher),
        Value::String(text) => (3_u8, text).hash(hasher),
        Value::Array(items) => {
            (4_u8, items.len()).hash(hasher);
            for item in items {
                hash_canonical(item, hasher);
            }
        }
        Value::Object(object) => {
            let mut keys: Vec<&String> = object.keys().collect();
            keys.sort();
            (5_u8, keys.len()).hash(hasher);
            for key in keys {
                key.hash(hasher);
                hash_canonical(&object[key], hasher);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_turn_that_works_in_silence_is_asked_to_wrap_up() {
        let mut quiet = ClosingReply::default();
        assert!(
            !quiet.needs_wrap_up(),
            "a plain answer with no tools needs nothing more"
        );
        quiet.text("I'll set up the pool now.");
        quiet.tool_step();
        quiet.tool_step();
        assert!(
            quiet.needs_wrap_up(),
            "words before the tools don't say how they went"
        );
        quiet.text("  \n");
        assert!(quiet.needs_wrap_up(), "whitespace is not a reply");
        quiet.text("The pool is running. Next: add another computer.");
        assert!(!quiet.needs_wrap_up());
        quiet.tool_step();
        assert!(
            quiet.needs_wrap_up(),
            "a later tool step needs its own closing words"
        );
        assert!(WRAP_UP_PROMPT.contains("Do not call any tools"));
    }

    #[test]
    fn words_after_a_tool_step_begin_a_paragraph() {
        let after = |said: &[&str], next: &str| {
            let mut turn = ClosingReply::default();
            for words in said {
                match *words {
                    "[step]" => turn.tool_step(),
                    words => turn.text(words),
                }
            }
            turn.break_before(next)
        };
        assert_eq!(after(&["Let me look.", "[step]"], "It is done."), "\n\n");
        assert_eq!(after(&["Let me look.\n", "[step]"], "Done."), "\n");
        assert_eq!(after(&["Let me look.", "[step]"], "\nDone."), "\n");
        assert_eq!(after(&["Let me look.", "[step]", "\n"], "Done."), "\n");
        for (said, next) in [
            (&["Let me look.\n", "[step]"][..], "\nDone."),
            (&["Let me look.", "\n\n", "[step]"], "Done."),
            // The same round goes on, nothing was said before, or nothing is said now.
            (&["Let me "], "look."),
            (&["Let me look.", "[step]", "It is "], "done."),
            (&["[step]"], "Done."),
            (&["Let me look.", "[step]"], " "),
        ] {
            assert_eq!(after(said, next), "", "{said:?} {next:?}");
        }
    }

    fn call<'a>(id: &'a str, tool: &'a str, args: &'a Value, at_ms: u64) -> StepCall<'a> {
        StepCall {
            id,
            helper: "",
            helper_name: "",
            tool,
            args,
            asks_helper: None,
            title: None,
            at_ms,
        }
    }

    #[test]
    fn chrome_steps_say_what_happens_in_the_window() {
        for (args, label) in [
            (
                json!({"request": "go to bbc.com and read it"}),
                "Opening https://bbc.com in Chrome",
            ),
            (
                json!({"action": "fill", "ref": "a-1", "text": "tea"}),
                "Typing “tea” in Chrome",
            ),
            (json!({}), "Reading the page in Chrome"),
        ] {
            assert_eq!(describe_step("ChromeHelper", &args).1, label);
        }
    }

    #[test]
    fn a_repeated_step_report_leaves_the_log_unchanged() {
        let args = json!({"query": "soup"});
        let mut activity = WorkActivity::default();
        activity.start(call("c1", "web_search", &args, 1));
        let saved = activity.clone();
        activity.start(call("c1", "web_search", &args, 40));
        assert_eq!(activity, saved);
        activity.finish_step("c1", true, 80);
        let finished = activity.clone();
        activity.finish_step("c1", true, 120);
        activity.finish_step("missing", false, 130);
        assert_eq!(activity, finished);
    }

    /// A small AI writes a call wrong, is told what to write, and writes it
    /// again. Six lines in red for that say that Sovra is broken, when the
    /// workflow is made in the end.
    #[test]
    fn a_call_that_is_put_right_is_one_step_and_never_in_red() {
        let args = json!({ "steps": [] });
        let states = |work: &WorkActivity| -> Vec<(String, StepState)> {
            work.steps
                .iter()
                .map(|step| (step.label.clone(), step.state))
                .collect()
        };
        let changing = |state| ("Changing a workflow".to_owned(), state);

        let mut work = WorkActivity::default();
        work.start(call("c1", "workflow_edit", &args, 10));
        work.turned_down("c1", "workflow_edit", 20);
        assert_eq!(states(&work), [changing(StepState::Running)]);
        assert_eq!(work.failed_steps(), 0);
        // What it looks up meanwhile is a step of its own, and the one that is
        // named.
        work.start(call("c2", "workflow_actions", &json!({}), 30));
        assert!(!work.status.contains("at once"), "{}", work.status);
        work.finish_step("c2", true, 40);
        work.start(call("c3", "workflow_edit", &args, 50));
        work.turned_down("c3", "workflow_edit", 60);
        work.start(call("c4", "workflow_edit", &args, 70));
        work.finish_step("c4", true, 90);
        assert_eq!(work.steps.len(), 2);
        assert_eq!(states(&work)[0], changing(StepState::Done));
        assert_eq!(work.steps[0].duration_ms(), Some(80));
        work.finish(true, 100);
        assert_eq!(work.summary(), "Worked through 2 steps");
        assert!(work.planned_or_built_a_workflow());
    }

    #[test]
    fn a_call_that_is_never_put_right_did_not_work() {
        for ok in [true, false] {
            let mut work = WorkActivity::default();
            work.start(call("c1", "workflow_edit", &json!({}), 10));
            work.turned_down("c1", "workflow_edit", 20);
            // Another tool of the same kind does not put it right.
            work.start(call("c2", "workflow_read", &json!({}), 30));
            work.finish_step("c2", true, 40);
            // Nothing of this is saved with the chat or sent to a phone.
            let saved = json!(work);
            assert!(!saved.to_string().contains("mending"), "{saved}");
            work.finish(ok, 50);
            assert_eq!(work.steps[0].state, StepState::Failed);
            assert_eq!(work.steps[0].duration_ms(), Some(10));
            assert_eq!((work.failed_steps(), work.cut_off_steps()), (1, 0));
            assert!(!work.planned_or_built_a_workflow());
        }
    }

    #[test]
    fn a_turn_that_only_builds_a_workflow_needs_no_log() {
        let after = |tools: &[(&str, bool)], ok: bool| {
            let mut work = WorkActivity::default();
            for (at, (tool, worked)) in tools.iter().enumerate() {
                let id = format!("c{at}");
                work.start(call(&id, tool, &json!({"name": "Say hello"}), 10));
                assert_eq!(
                    work.only_about_a_workflow(),
                    tools[..=at]
                        .iter()
                        .all(|(tool, _)| tool.starts_with("workflow_")),
                    "while it goes on: {tools:?}"
                );
                work.finish_step(&id, *worked, 20);
            }
            work.finish(ok, 30);
            work.only_about_a_workflow()
        };
        assert!(after(&[("workflow_create", true)], true));
        assert!(after(&[("workflow_plan", true)], true));
        let looked_first = [
            ("workflow_list", true),
            ("workflow_read", true),
            ("workflow_actions", true),
            ("workflow_edit", true),
        ];
        assert!(after(&looked_first, true));
        // Put right by the next try: the picture has it as it should be.
        let again = [("workflow_edit", false), ("workflow_edit", true)];
        assert!(after(&again, true));

        assert!(!after(
            &[("workflow_edit", true), ("workflow_edit", false)],
            true
        ));
        assert!(!after(&[("workflow_edit", true)], false), "it was stopped");
        // Something else was done as well, and nothing else shows that.
        assert!(!after(
            &[("web_search", true), ("workflow_edit", true)],
            true
        ));
        assert!(!WorkActivity::default().only_about_a_workflow());
    }

    #[test]
    fn building_a_workflow_reads_as_plain_sentences() {
        let (kind, label) = describe_step("workflow_create", &json!({"name": "File my invoices"}));
        assert_eq!(kind, StepKind::Write);
        assert_eq!(label, "Starting a workflow called “File my invoices”");
        for tool in [
            "workflow_list",
            "workflow_actions",
            "workflow_read",
            "workflow_plan",
            "workflow_edit",
        ] {
            let (kind, label) = describe_step(tool, &json!({}));
            assert_ne!(kind, StepKind::Other, "{tool} has words of its own");
            assert!(!label.contains('_') && !label.starts_with("Using"));
        }
    }

    #[test]
    fn known_tools_read_as_plain_sentences() {
        let (kind, label) = describe_step("web_search", &json!({"query": "best soup"}));
        assert_eq!(kind, StepKind::Search);
        assert_eq!(label, "Searching the web for “best soup”");
        let (_, label) = describe_step(
            "run_terminal_command",
            &json!({"command": "npm  run\nbuild"}),
        );
        assert_eq!(label, "Running “npm run build”");
        let (kind, label) = describe_step("save_artifact", &json!({}));
        assert_eq!((kind, label.as_str()), (StepKind::Save, "Saving"));
    }

    #[test]
    fn unknown_tools_get_readable_names_not_json() {
        let (kind, label) = describe_step("GoogleCalendar.list_events", &json!({"x": 1}));
        assert_eq!(kind, StepKind::Other);
        assert_eq!(label, "Using googlecalendar list events");
        assert_eq!(describe_step("", &json!(null)).1, "Using a tool");
    }

    #[test]
    fn long_arguments_are_clipped_on_character_boundaries() {
        let long = "茶".repeat(200);
        let (_, label) = describe_step("web_search", &json!({ "query": long }));
        assert!(label.chars().count() <= MAX_LABEL_CHARS);
        assert!(label.ends_with('…') || label.ends_with("…”"));
    }

    #[test]
    fn searches_and_addresses_read_naturally() {
        let (_, label) = describe_step(
            "web_search",
            &json!({"queries": ["louvre hours", "british museum hours"]}),
        );
        assert_eq!(
            label,
            "Searching the web for “louvre hours, british museum hours”"
        );
        let (_, label) = describe_step(
            "read_web_page",
            &json!({"url": "https://www.louvre.fr/en/visit/"}),
        );
        assert_eq!(label, "Reading “louvre.fr/en/visit”");
    }

    #[test]
    fn long_requests_keep_their_closing_quote_and_status_has_one_ellipsis() {
        let mut log = WorkActivity::default();
        let request = json!({"request": "What are today's opening hours of the Louvre and the British Museum in London?"});
        log.start(StepCall {
            asks_helper: Some("Web Search helper"),
            title: None,
            ..call("a", "WebSearchAgent", &request, 0)
        });
        let label = &log.steps[0].label;
        assert!(label.ends_with("…”"), "{label}");
        assert!(label.chars().count() <= MAX_LABEL_CHARS, "{label}");
        assert!(!log.status.contains("……"), "{}", log.status);
        let task = log.helpers[0]
            .task
            .as_deref()
            .expect("the lane says what it was asked");
        assert!(task.chars().count() <= MAX_TASK_CHARS);
    }

    #[test]
    fn helper_names_say_helper() {
        assert_eq!(
            helper_display_name("Web Search Specialist"),
            "Web Search helper"
        );
        assert_eq!(
            helper_display_name("Deep Research Pipeline"),
            "Deep Research helper"
        );
        assert_eq!(helper_display_name("Agent"), "Helper");
    }

    #[test]
    fn steps_start_once_and_finish_with_durations() {
        let mut log = WorkActivity::default();
        let args = json!({"query": "soup"});
        log.start(call("c1", "web_search", &args, 100));
        log.start(call("c1", "web_search", &args, 150));
        assert_eq!(log.steps.len(), 1, "a re-reported call is one step");
        assert_eq!(log.status, "Searching the web for “soup”…");
        log.finish_step("c1", true, 1_300);
        assert_eq!(log.steps[0].state, StepState::Done);
        assert_eq!(log.steps[0].duration_ms(), Some(1_200));
        assert_eq!(log.status, "Working out what to do next…");
        log.finish(true, 2_500);
        assert!(log.finished && !log.stopped);
        assert_eq!(log.status, "Worked through 1 step in 2.5s");
    }

    #[test]
    fn parallel_helpers_get_their_own_lanes() {
        let mut log = WorkActivity::default();
        let request = json!({"request": "find a recipe"});
        let ask = |id, tool, name| StepCall {
            asks_helper: Some(name),
            title: None,
            ..call(id, tool, &request, 0)
        };
        log.start(ask("a", "WebSearchAgent", "Web Search helper"));
        log.start(ask("b", "CodingAgent", "Coding helper"));
        assert_eq!(log.running().count(), 2);
        assert!(log.status.starts_with("Doing 2 things at once"));
        let query = json!({"query": "soup"});
        log.start(StepCall {
            helper: "a",
            helper_name: "Web Search helper",
            ..call("a.1", "web_search", &query, 10)
        });
        let lane = &log.helpers[0];
        assert_eq!(lane.steps, 1);
        assert_eq!(lane.doing.as_deref(), Some("Searching the web for “soup”"));
        log.finish_step("a.1", true, 20);
        assert_eq!(log.helpers[0].doing, None);
        log.finish_step("a", true, 30);
        log.finish_step("b", false, 40);
        assert_eq!(log.helpers[0].state, StepState::Done);
        assert_eq!(log.helpers[1].state, StepState::Failed);
        assert_eq!(
            log.steps[0].label,
            "Asking the Web Search helper about “find a recipe”"
        );
    }

    #[test]
    fn stopping_early_settles_running_work_as_failed() {
        let mut log = WorkActivity::default();
        let args = json!({});
        log.start(call("c1", "web_search", &args, 0));
        log.finish(false, 5_000);
        assert_eq!(log.steps[0].state, StepState::Failed);
        assert_eq!(
            log.status,
            "Stopped after trying 1 step in 5.0s · 1 not finished"
        );
    }

    #[test]
    fn a_step_that_did_not_work_is_not_one_worked_through() {
        let ended = |steps: &[bool], ok: bool| {
            let mut log = WorkActivity::default();
            let args = json!({});
            for (n, worked) in steps.iter().enumerate() {
                let id = format!("c{n}");
                log.start(call(&id, "web_search", &args, 0));
                log.finish_step(&id, *worked, 1);
            }
            log.finish(ok, 3_000);
            log.status
        };
        assert_eq!(ended(&[true, true], true), "Worked through 2 steps in 3.0s");
        assert_eq!(
            ended(&[true, false], true),
            "Worked through 1 step in 3.0s · 1 didn’t work"
        );
        assert_eq!(
            ended(&[false], true),
            "Tried 1 step in 3.0s · 1 didn’t work"
        );
        assert_eq!(
            ended(&[true, true, false, false], false),
            "Stopped after 2 steps in 3.0s · 2 didn’t work"
        );
    }

    #[test]
    fn a_failed_step_too_old_to_be_kept_is_still_counted() {
        let mut log = WorkActivity::default();
        let args = json!({});
        let many = MAX_SHOWN_STEPS + 2;
        for n in 0..many {
            let id = format!("c{n}");
            log.start(call(&id, "web_search", &args, 0));
            log.finish_step(&id, n != 0, 1);
        }
        log.finish(true, 0);
        assert!(log.steps.iter().all(|step| step.state == StepState::Done));
        let through = many - 1;
        assert_eq!(
            log.status,
            format!("Worked through {through} steps · 1 didn’t work")
        );
        // Kept with the chat, and nowhere to be seen when there is nothing to count.
        let saved = serde_json::to_string(&log).unwrap();
        assert_eq!(serde_json::from_str::<WorkActivity>(&saved).unwrap(), log);
        let clean = serde_json::to_value(WorkActivity::default()).unwrap();
        assert!(clean.get("hidden_failed").is_none(), "{clean}");
    }

    #[test]
    fn the_snapshot_stays_bounded() {
        let mut log = WorkActivity::default();
        let args = json!({});
        for n in 0..(MAX_SHOWN_STEPS + 15) {
            let id = format!("c{n}");
            log.start(call(&id, "web_search", &args, 0));
            log.finish_step(&id, true, 1);
        }
        assert_eq!(log.steps.len(), MAX_SHOWN_STEPS);
        assert_eq!(
            log.total_steps(),
            u32::try_from(MAX_SHOWN_STEPS + 15).unwrap()
        );
    }

    #[test]
    fn calls_that_differ_in_any_way_are_counted_apart() {
        let variants = [
            json!({"a": "1"}),
            json!({"a": 1}),
            json!({"a": 1.0}),
            json!({"a": [1]}),
            json!({"a": [[1]]}),
            json!({"a": {"b": 1}}),
            json!({"a": null}),
            json!({"a": true}),
            json!({"a": "", "b": ""}),
            json!({"a": ["", ""]}),
            json!({"ab": ""}),
            json!([]),
            json!({}),
        ];
        let digests: std::collections::HashSet<_> = variants
            .iter()
            .map(|args| call_digest("tool", args))
            .collect();
        assert_eq!(digests.len(), variants.len());
        assert_ne!(
            call_digest("tool", &variants[0]),
            call_digest("other", &variants[0])
        );
        let nested = json!({"x": {"b": [1, {"d": 2, "c": 3}], "a": "y"}});
        let reordered = json!({"x": {"a": "y", "b": [1, {"c": 3, "d": 2}]}});
        assert_eq!(
            call_digest("tool", &nested),
            call_digest("tool", &reordered)
        );
    }

    #[test]
    fn repeat_guard_refuses_the_same_call_after_the_limit() {
        let mut guard = RepeatGuard::default();
        let a = json!({"query": "soup", "page": 1});
        let same = json!({"page": 1, "query": "soup"});
        for _ in 0..REPEAT_LIMIT {
            assert!(guard.allow("inv", "web_search", &a));
        }
        assert!(
            !guard.allow("inv", "web_search", &same),
            "key order does not matter"
        );
        assert!(guard.allow("inv", "web_search", &json!({"query": "stew"})));
        assert!(
            guard.allow("other", "web_search", &a),
            "a new turn starts fresh"
        );
    }

    #[test]
    fn repeat_guard_forgets_old_invocations() {
        let mut guard = RepeatGuard::default();
        for n in 0..(REMEMBERED_INVOCATIONS * 3) {
            guard.allow(&n.to_string(), "t", &json!({}));
        }
        assert_eq!(guard.invocations.len(), REMEMBERED_INVOCATIONS);
    }

    #[test]
    fn durations_read_naturally() {
        assert_eq!(format_duration(0), "0.0s");
        assert_eq!(format_duration(1_250), "1.2s");
        assert_eq!(format_duration(42_000), "42s");
        assert_eq!(format_duration(125_000), "2m 05s");
    }

    #[test]
    fn step_limit_errors_are_recognised() {
        assert!(is_step_limit_error("agent: Max iterations (25) exceeded"));
        assert!(!is_step_limit_error("network down"));
    }
}
