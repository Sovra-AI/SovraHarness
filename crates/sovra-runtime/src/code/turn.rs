//! One Code session's side of the helper's tools: the permission check, approval
//! cards, project file IO, checkpoints and commands. The helper loop itself lives in
//! `sovra-adk`; this is the [`ProjectAccess`] it calls.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use super::Events;
use sovra_core::Event;
use sovra_core::code::agent_files::AgentOverride;
use sovra_core::code::agent_registry::{AgentRegistry, ResolvedAgent};
use sovra_core::code::held::{HeldChoices, HeldSetting, settled_by_mode};
use sovra_core::code::question::{self, QuestionPrompt, QuestionReply};
use sovra_core::code::skills::{self, CodeSkill, SkillFiles};
use sovra_core::code::subagent::{self, SubagentRequest};
use sovra_core::code::unfinished::can_change;
use sovra_core::code::webfetch::WebFetchRequest;
use sovra_core::code::{
    AskReason, CallKind, CallState, Catastrophe, CheckContext, CheckpointLog, CodeAgent,
    CodeAnswer, CodeCall, CodeEvent, CodeToolOutcome, CodeToolRequest, DEFAULT_READ_LINES,
    Decision, DenyReason, FileChange, PermissionMode, PermissionRule, PermissionSet, ProjectAccess,
    ProjectFileError, ProjectFiles, RuleTarget, ToolAction, alternate_name, apply_edit,
    did_you_mean, format_glob, format_grep, format_listing, glob_patterns, not_found_message,
    number_lines, output_tail, readable, session_rules, validate_todos,
};
use sovra_core::terminal::{CallStatus, HostOs, TerminalEvent};
use tokio::sync::oneshot;

use crate::terminal::CommandHost;

pub(super) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Each critical section is a single map or value update.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// An approval card waiting for its answer.
#[derive(Debug)]
pub(super) struct Waiting {
    reply: oneshot::Sender<CodeAnswer>,
    proposal: Option<RuleTarget>,
    /// What the step would do, judged again when the mode changes. `None` for a
    /// step Sovra cannot judge: it waits for the person whatever the mode.
    recheck: Option<Recheck>,
}

/// What a waiting step is judged by when the person picks another mode.
#[derive(Debug, Clone)]
pub(super) struct Recheck {
    pub(super) actions: Vec<ToolAction>,
    /// The subagent it runs as; `None` for the session's own helper.
    pub(super) agent: Option<ResolvedAgent>,
    pub(super) os: HostOs,
}

/// A delivered answer and the rule "Always allow this" would save, if the call
/// proposed one.
#[derive(Debug)]
pub(super) struct Answered {
    pub(super) proposal: Option<RuleTarget>,
}

/// A question card waiting for its reply, with the questions it asked.
type WaitingQuestion = (oneshot::Sender<QuestionReply>, Vec<QuestionPrompt>);

/// State one session shares between the runtime actor and its running turn.
#[derive(Debug)]
pub(super) struct Shared {
    pub(super) session_id: String,
    /// Plan items still pending or in progress after the latest `update_todos`.
    pub(super) plan_open: AtomicUsize,
    pub(super) root: String,
    pub(super) mode: Mutex<PermissionMode>,
    /// The agent's preset followed by the project's rules, plus saved approvals.
    pub(super) rules: Mutex<PermissionSet>,
    /// The project's configured rules and `default_agent`, kept so the preset can be
    /// rebuilt when the mode changes (Plan runs as `OpenCode`'s plan agent).
    configured: Mutex<(Vec<PermissionRule>, Option<String>)>,
    /// The built-in agents with the project's agent files applied, re-read every turn.
    agents: Mutex<AgentRegistry>,
    /// The agent the developer picked for this project, if any.
    chosen: Mutex<Option<String>>,
    /// The project instructions of the current turn, handed to subagents too.
    instructions: Mutex<Vec<sovra_core::code::ProjectInstruction>>,
    /// Question cards waiting for an answer, by call id, with their questions.
    questions: Mutex<HashMap<String, WaitingQuestion>>,
    /// Approval cards waiting for an answer, by call id, with the rule "Always allow
    /// this" would save.
    pub(super) waiting: Mutex<HashMap<String, Waiting>>,
    pub(super) checkpoints: Mutex<CheckpointLog>,
    pub(super) visual_revision: AtomicU64,
    result_files: Mutex<std::collections::BTreeSet<String>>,
    pub(super) snapshots: AtomicBool,
    /// The turn now running (or last run); checkpoints are recorded under it.
    pub(super) turn: Mutex<u32>,
    /// Shadow snapshot trees taken before each turn, by turn number.
    pub(super) trees: Mutex<Vec<(u32, String)>>,
    /// Completed states delimit the paths owned by each recorded turn.
    after_trees: Mutex<Vec<(u32, String)>>,
    rewind_points: Mutex<Vec<super::store::RewindPoint>>,
    /// Nested instruction files already shown to the helper this session, by
    /// project-relative path, so each is injected once.
    pub(super) shown_instructions: Mutex<std::collections::BTreeSet<String>>,
    /// Background commands still running, by call id. Owned tasks: aborting one
    /// stops its process tree.
    jobs: Mutex<Vec<(String, String, tokio::task::JoinHandle<()>)>>,
    active_jobs: AtomicUsize,
    /// Results of finished background commands the helper hasn't been told yet.
    notices: Mutex<Vec<String>>,
    /// Sovra's own notes for the turn that is running (another agent joined),
    /// handed to the helper with its next step's result.
    notes: Mutex<Vec<String>>,
    /// Wakes the owning actor; delivery never directly starts model work.
    wake: Mutex<Option<async_channel::Sender<String>>>,
    /// Another engine's own conversation for this project (engine id, its session
    /// id), saved so the conversation can be reopened after a restart.
    pub(super) engine_session: Mutex<Option<(String, String)>>,
    /// The engine's pay-as-you-go key had no credit, so this project starts the
    /// engine without it and the person's plan sign-in is used.
    pub(super) engine_without_key: AtomicBool,
    /// Messages typed while the helper works. The actor adds and removes them;
    /// the running turn takes the steered ones between steps.
    pub(super) inbox: Mutex<sovra_core::code::inbox::Inbox>,
    /// Sovra stopped in the middle of a request, and a step of it may already have
    /// happened: until a request ends well, every change asks
    /// (`sovra_core::code::decide_carefully`).
    careful: AtomicBool,
    /// Choices made while the helper works that wait for its current step to end.
    held: Mutex<HeldChoices>,
}

impl Shared {
    pub(super) fn saved(
        &self,
        history: Option<sovra_adk::CodeHistory>,
        transcript: sovra_core::code::CodeTranscript,
    ) -> super::store::Conversation {
        super::store::Conversation {
            version: 1,
            session_id: self.session_id.clone(),
            folder: self.root.clone(),
            transcript,
            history,
            checkpoints: lock(&self.checkpoints).clone(),
            turn: *lock(&self.turn),
            next_call: 1,
            trees: lock(&self.trees).clone(),
            after_trees: lock(&self.after_trees).clone(),
            rewind_points: lock(&self.rewind_points).clone(),
            shown_instructions: lock(&self.shown_instructions).clone(),
            notices: lock(&self.notices).clone(),
            engine_session: lock(&self.engine_session).clone(),
        }
    }

    pub(super) fn restore(&self, saved: &super::store::Conversation) {
        *lock(&self.checkpoints) = saved.checkpoints.clone();
        *lock(&self.turn) = saved.turn;
        lock(&self.trees).clone_from(&saved.trees);
        lock(&self.after_trees).clone_from(&saved.after_trees);
        lock(&self.rewind_points).clone_from(&saved.rewind_points);
        lock(&self.shown_instructions).clone_from(&saved.shown_instructions);
        lock(&self.notices).clone_from(&saved.notices);
        lock(&self.engine_session).clone_from(&saved.engine_session);
    }

    pub(super) fn new(session_id: &str, root: &str, mode: PermissionMode) -> Self {
        Self {
            session_id: session_id.to_owned(),
            plan_open: AtomicUsize::new(0),
            root: root.to_owned(),
            mode: Mutex::new(mode),
            rules: Mutex::new(PermissionSet {
                rules: session_rules(CodeAgent::for_session(mode, None), &[]),
                approvals: Vec::new(),
            }),
            configured: Mutex::new((Vec::new(), None)),
            agents: Mutex::new(AgentRegistry::default()),
            chosen: Mutex::new(None),
            instructions: Mutex::new(Vec::new()),
            questions: Mutex::new(HashMap::new()),
            waiting: Mutex::new(HashMap::new()),
            checkpoints: Mutex::new(CheckpointLog::default()),
            result_files: Mutex::default(),
            visual_revision: AtomicU64::default(),
            snapshots: AtomicBool::new(true),
            turn: Mutex::new(0),
            trees: Mutex::new(Vec::new()),
            after_trees: Mutex::new(Vec::new()),
            rewind_points: Mutex::new(Vec::new()),
            shown_instructions: Mutex::new(std::collections::BTreeSet::new()),
            jobs: Mutex::new(Vec::new()),
            active_jobs: AtomicUsize::new(0),
            notices: Mutex::new(Vec::new()),
            notes: Mutex::new(Vec::new()),
            wake: Mutex::new(None),
            engine_session: Mutex::new(None),
            engine_without_key: AtomicBool::new(false),
            inbox: Mutex::new(sovra_core::code::inbox::Inbox::default()),
            careful: AtomicBool::new(false),
            held: Mutex::new(HeldChoices::default()),
        }
    }

    /// Keeps the snapshot taken just before the next turn.
    #[cfg(test)]
    pub(super) fn record_tree(&self, tree: String) {
        let next = *lock(&self.turn) + 1;
        let mut trees = lock(&self.trees);
        trees.retain(|(turn, _)| *turn != next);
        trees.push((next, tree));
    }

    /// Keeps the snapshot taken as `turn` began (its task takes it first thing).
    pub(super) fn record_tree_at(&self, turn: u32, tree: String) {
        let mut trees = lock(&self.trees);
        trees.retain(|(kept, _)| *kept != turn);
        trees.push((turn, tree));
    }

    /// The snapshot taken before `turn`, if one was kept.
    pub(super) fn tree_before(&self, turn: u32) -> Option<String> {
        lock(&self.trees)
            .iter()
            .find(|(t, _)| *t == turn)
            .map(|(_, tree)| tree.clone())
    }

    /// Drops snapshots for `turn` and later: after a revert they describe states
    /// the folder no longer reached.
    pub(super) fn forget_trees_from(&self, turn: u32) {
        lock(&self.trees).retain(|(t, _)| *t < turn);
        lock(&self.after_trees).retain(|(t, _)| *t < turn);
    }

    pub(super) fn remember_rewind(
        &self,
        history: sovra_adk::CodeHistoryMark,
        transcript: &sovra_core::code::CodeTranscript,
    ) {
        let turn = *lock(&self.turn);
        let mut points = lock(&self.rewind_points);
        points.retain(|point| point.turn < turn && point.cursor >= transcript.removed_entries);
        points.push(super::store::RewindPoint {
            turn,
            history,
            cursor: transcript.cursor(),
            todos: transcript.todos.clone(),
            shown_instructions: lock(&self.shown_instructions).clone(),
        });
    }

    /// The request whose saved point starts at transcript position `cursor`.
    pub(super) fn turn_at(&self, cursor: usize) -> Option<u32> {
        lock(&self.rewind_points)
            .iter()
            .find(|point| point.cursor == cursor)
            .map(|point| point.turn)
    }

    pub(super) fn rewind_point(&self, turn: u32) -> Option<super::store::RewindPoint> {
        lock(&self.rewind_points)
            .iter()
            .find(|point| point.turn == turn)
            .cloned()
    }

    pub(super) fn finish_rewind(&self, point: &super::store::RewindPoint) {
        self.forget_trees_from(point.turn);
        lock(&self.checkpoints).truncate(point.turn);
        lock(&self.rewind_points).retain(|p| p.turn < point.turn);
        lock(&self.shown_instructions).clone_from(&point.shown_instructions);
        *lock(&self.turn) = point.turn - 1;
        lock(&self.notices).clear();
    }

    pub(super) fn record_completed_tree(&self, tree: Option<String>) {
        let turn = *lock(&self.turn);
        let mut completed = lock(&self.after_trees);
        completed.retain(|(t, _)| *t != turn);
        if let Some(tree) = tree {
            completed.push((turn, tree));
        }
    }

    pub(super) fn restore_spans(&self, from: u32) -> Result<Vec<(String, String)>, String> {
        let turn = *lock(&self.turn);
        let trees = lock(&self.trees);
        let completed = lock(&self.after_trees);
        if from == 0 || from > turn {
            return Err("No completed snapshot was kept for that request.".into());
        }
        (from..=turn).map(|number| {
            let before = trees.iter().find(|(t, _)| *t == number);
            let after = completed.iter().find(|(t, _)| *t == number);
            match (before, after) {
                (Some((_, before)), Some((_, after))) => Ok((before.clone(), after.clone())),
                _ => Err("That request has no complete before-and-after snapshot. Its files were preserved.".into()),
            }
        }).collect()
    }

    /// Follows a new mode at once: the next step is judged by it, and a step
    /// already waiting runs now when the new mode allows all of it.
    /// Returns how many waiting steps the new mode answered, so the conversation can
    /// say so instead of a question vanishing without a word.
    pub(super) fn set_mode(&self, mode: PermissionMode) -> usize {
        *lock(&self.mode) = mode;
        self.rebuild_rules();
        self.settle_by_mode()
    }

    /// How much the helper may do without asking, now.
    pub(super) fn mode(&self) -> PermissionMode {
        *lock(&self.mode)
    }

    /// Answers Allow for each waiting step the current mode no longer asks about.
    /// The step checks the rules once more before it runs, so a deny still wins.
    ///
    /// Auto never asks, so every card left open from the earlier mode is answered
    /// Allow, including steps Sovra cannot judge. Both Sovra's own helper and other
    /// engines check the step again after an answer, so a Never-allow rule or the
    /// catastrophic list still refuses it.
    fn settle_by_mode(&self) -> usize {
        let mode = *lock(&self.mode);
        let mut waiting = lock(&self.waiting);
        if mode == PermissionMode::Auto {
            let mut answered = 0;
            for (_, card) in waiting.drain() {
                answered += usize::from(card.reply.send(CodeAnswer::Allow).is_ok());
            }
            return answered;
        }
        let settled: Vec<String> = waiting
            .iter()
            .filter_map(|(call_id, card)| {
                let recheck = card.recheck.as_ref()?;
                let rules = match &recheck.agent {
                    Some(agent) => self.rules_for(agent),
                    None => lock(&self.rules).clone(),
                };
                let context = CheckContext {
                    mode,
                    sandboxed: false,
                    os: recheck.os,
                };
                settled_by_mode(
                    recheck
                        .actions
                        .iter()
                        .map(|action| self.judge(&rules, action, context)),
                )
                .then(|| call_id.clone())
            })
            .collect();
        let mut answered = 0;
        for call_id in settled {
            if let Some(card) = waiting.remove(&call_id) {
                answered += usize::from(card.reply.send(CodeAnswer::Allow).is_ok());
            }
        }
        answered
    }

    /// Holds a choice made while the helper works; returns what is held now.
    pub(super) fn hold(
        &self,
        setting: HeldSetting,
        value: String,
        shown: String,
        in_use: Option<String>,
    ) -> HeldChoices {
        let mut held = lock(&self.held);
        held.choose(setting, value, shown, in_use);
        held.clone()
    }

    /// Drops a held choice that was set another way; `Some` with what is held now
    /// when one was dropped.
    pub(super) fn forget_held(&self, setting: &HeldSetting) -> Option<HeldChoices> {
        let mut held = lock(&self.held);
        held.forget(setting).then(|| held.clone())
    }

    /// Sovra's own helper reads its held choices at its next request; `Some` with
    /// what is still held when any were waiting.
    pub(super) fn own_helper_held_applied(&self) -> Option<HeldChoices> {
        let mut held = lock(&self.held);
        held.own_helper_applied().then(|| held.clone())
    }

    /// Takes another helper's held choices to tell it now.
    pub(super) fn take_held_engine(&self) -> Vec<(String, String)> {
        lock(&self.held).take_engine()
    }

    pub(super) fn held(&self) -> HeldChoices {
        lock(&self.held).clone()
    }

    /// The agent this session runs as: Plan mode's `plan`, else the developer's
    /// pick, else the project's `default_agent`, else `build`. `None` only when the
    /// project's files disabled every primary agent.
    pub(super) fn agent(&self) -> Option<ResolvedAgent> {
        let default_agent = lock(&self.configured).1.clone();
        let chosen = lock(&self.chosen).clone();
        let mode = *lock(&self.mode);
        lock(&self.agents)
            .session_agent(mode, chosen.as_deref(), default_agent.as_deref())
            .cloned()
    }

    fn rebuild_rules(&self) {
        let rules = match self.agent() {
            Some(agent) => self.preset(&agent),
            None => session_rules(CodeAgent::Build, &lock(&self.configured).0),
        };
        lock(&self.rules).rules = rules;
    }

    /// `agent`'s preset (or `OpenCode`'s default ruleset for a project's own agent),
    /// the project's rules, then the agent's own rules, as `OpenCode` orders them.
    fn preset(&self, agent: &ResolvedAgent) -> Vec<PermissionRule> {
        agent.rules(&lock(&self.configured).0)
    }

    /// What a subagent running as `agent` checks against: that agent's preset with
    /// this session's saved approvals.
    pub(super) fn rules_for(&self, agent: &ResolvedAgent) -> PermissionSet {
        PermissionSet {
            rules: self.preset(agent),
            approvals: lock(&self.rules).approvals.clone(),
        }
    }

    /// Takes the project's agent files, in load order, and re-applies the rules.
    pub(super) fn set_agent_files(&self, files: Vec<AgentOverride>) {
        *lock(&self.agents) = AgentRegistry::resolve(files);
        self.rebuild_rules();
    }

    /// The project's agents as last read.
    pub(super) fn registry(&self) -> AgentRegistry {
        lock(&self.agents).clone()
    }

    /// Follows the developer's pick of agent (`None` for the project's default).
    pub(super) fn set_chosen(&self, agent: Option<String>) {
        *lock(&self.chosen) = agent;
        self.rebuild_rules();
    }

    /// Keeps this turn's project instructions for the subagents it starts.
    pub(super) fn set_instructions(&self, files: Vec<sovra_core::code::ProjectInstruction>) {
        *lock(&self.instructions) = files;
    }

    /// The system prompt an agent file gives the session's agent, with its id.
    pub(super) fn agent_prompt(&self) -> Option<(String, String)> {
        let agent = self.agent()?;
        agent.system.map(|system| (agent.id, system))
    }

    /// Delivers `answer` to its card. Returns `None` when no card waits under that id.
    pub(super) fn answer(&self, call_id: &str, answer: CodeAnswer) -> Option<Answered> {
        let waiting = lock(&self.waiting).remove(call_id)?;
        waiting.reply.send(answer).ok()?;
        Some(Answered {
            proposal: waiting.proposal,
        })
    }

    /// Puts up an approval card for a step another engine wants to run, and
    /// returns where its answer arrives. Stop and shutdown answer it Decline.
    pub(super) fn wait_for(
        &self,
        call_id: &str,
        proposal: Option<RuleTarget>,
        recheck: Option<Recheck>,
    ) -> oneshot::Receiver<CodeAnswer> {
        let (reply, answer) = oneshot::channel();
        lock(&self.waiting).insert(
            call_id.to_owned(),
            Waiting {
                reply,
                proposal,
                recheck,
            },
        );
        answer
    }

    /// Whether the folder differs from how the current request found it, by the
    /// snapshots taken around it. This is how a request run by another engine,
    /// which edits files itself, is known to be undoable.
    pub(super) fn snapshot_changed(&self) -> bool {
        let turn = *lock(&self.turn);
        let before = lock(&self.trees)
            .iter()
            .find(|(t, _)| *t == turn)
            .map(|(_, tree)| tree.clone());
        let after = lock(&self.after_trees)
            .iter()
            .find(|(t, _)| *t == turn)
            .map(|(_, tree)| tree.clone());
        matches!((before, after), (Some(before), Some(after)) if before != after)
    }

    /// Forgets the current request's snapshots once its files were put back.
    pub(super) fn forget_current_snapshot(&self) {
        let turn = *lock(&self.turn);
        self.forget_trees_from(turn);
    }

    /// Adds a saved approval to this session's checks.
    pub(super) fn approve(&self, target: RuleTarget) {
        lock(&self.rules).approve(target);
    }

    /// Drops every saved approval from this session's checks.
    pub(super) fn forget_approvals(&self) {
        lock(&self.rules).approvals.clear();
    }

    /// Replaces the configured rules and default agent (from `opencode.json`), keeping
    /// approvals. The agent's preset is put in front of them.
    pub(super) fn set_rules(&self, rules: Vec<PermissionRule>, default_agent: Option<String>) {
        *lock(&self.configured) = (rules, default_agent);
        self.rebuild_rules();
    }

    /// What this session's rules say about `action`.
    pub(super) fn decision(&self, action: &ToolAction, context: CheckContext) -> Decision {
        self.judge(&lock(&self.rules), action, context)
    }

    /// What `rules` say about `action`, the more carefully after an interruption.
    pub(super) fn judge(
        &self,
        rules: &PermissionSet,
        action: &ToolAction,
        context: CheckContext,
    ) -> Decision {
        if self.careful() {
            sovra_core::code::decide_carefully(rules, action, context)
        } else {
            sovra_core::code::decide(rules, action, context)
        }
    }

    /// Whether every change asks, because of an interruption ([`Self::careful`]).
    pub(super) fn careful(&self) -> bool {
        self.careful.load(Ordering::Acquire)
    }

    pub(super) fn set_careful(&self, careful: bool) {
        self.careful.store(careful, Ordering::Release);
    }

    /// Delivers a reply to a question card after checking it fits the card.
    pub(super) fn answer_question(
        &self,
        call_id: &str,
        reply: QuestionReply,
    ) -> Result<(), String> {
        let mut questions = lock(&self.questions);
        let (_, asked) = questions
            .get(call_id)
            .ok_or("That question is no longer waiting for an answer.")?;
        question::check_reply(asked, &reply)?;
        let (sender, _) = questions
            .remove(call_id)
            .ok_or("That question is no longer waiting for an answer.")?;
        sender
            .send(reply)
            .map_err(|_| "That question is no longer waiting for an answer.".to_owned())
    }

    /// Remembers a background job so it can be stopped with the session.
    fn add_job(&self, call_id: String, command: String, task: tokio::task::JoinHandle<()>) {
        let mut jobs = lock(&self.jobs);
        jobs.retain(|(_, _, task)| !task.is_finished());
        jobs.push((call_id, command, task));
    }

    /// Stops every background command (archive, shutdown). A plain Stop leaves them:
    /// a dev server outlives the turn that started it, as in `OpenCode`.
    pub(super) fn stop_jobs(&self) {
        for (_, _, task) in lock(&self.jobs).drain(..) {
            task.abort();
        }
    }

    /// File/worktree restoration waits until process owners have actually dropped.
    pub(super) async fn cancel_jobs(&self) {
        let jobs: Vec<_> = lock(&self.jobs).drain(..).collect();
        for (_, _, task) in &jobs {
            task.abort();
        }
        for (_, _, task) in jobs {
            let _ = task.await;
        }
    }

    /// How many background commands are still running.
    pub(super) fn running_jobs(&self) -> usize {
        self.active_jobs.load(Ordering::Acquire)
    }

    pub(super) fn push_notice(&self, notice: String) {
        lock(&self.notices).push(notice);
        self.wake();
    }

    fn wake(&self) {
        if let Some(wake) = lock(&self.wake).as_ref() {
            let _ = wake.try_send(self.session_id.clone());
        }
    }

    pub(super) fn set_wake(&self, wake: async_channel::Sender<String>) {
        *lock(&self.wake) = Some(wake);
    }

    pub(super) fn with_inbox<R>(
        &self,
        change: impl FnOnce(&mut sovra_core::code::inbox::Inbox) -> R,
    ) -> R {
        change(&mut lock(&self.inbox))
    }

    /// The waiting messages, for [`CodeEvent::Inbox`].
    pub(super) fn inbox_event(&self) -> CodeEvent {
        CodeEvent::Inbox {
            session_id: self.session_id.clone(),
            messages: lock(&self.inbox).messages().to_vec(),
        }
    }

    /// A note from Sovra for the helper's next model call in the turn that runs.
    pub(super) fn push_note(&self, note: String) {
        lock(&self.notes).push(note);
    }

    /// The notes not yet handed over. A new request carries its own note about the
    /// other agents, so what is left from the last turn is dropped then.
    pub(super) fn take_notes(&self) -> Vec<String> {
        std::mem::take(&mut *lock(&self.notes))
    }

    pub(super) fn has_notices(&self) -> bool {
        !lock(&self.notices).is_empty()
    }

    /// The finished-job notices queued since the last turn, oldest first.
    pub(super) fn take_notices(&self) -> Vec<String> {
        std::mem::take(&mut *lock(&self.notices))
    }

    pub(super) fn goal_background(&self) -> Vec<String> {
        lock(&self.jobs)
            .iter()
            .filter(|(_, _, task)| !task.is_finished())
            .map(|(id, command, _)| format!("{id}: {command}"))
            .collect()
    }

    pub(super) fn goal_notices(&self) -> Vec<String> {
        let notices = lock(&self.notices);
        let mut recent = notices.iter().rev().take(128).cloned().collect::<Vec<_>>();
        recent.reverse();
        if notices.len() > recent.len() {
            recent.insert(
                0,
                "Older background results were omitted; they are not verified by this review."
                    .into(),
            );
        }
        recent
    }

    /// Declines every waiting card (Stop, archive, shutdown).
    pub(super) fn decline_all(&self) {
        for (_, (sender, _)) in lock(&self.questions).drain() {
            let _ = sender.send(QuestionReply::Dismissed { note: None });
        }
        for (_, waiting) in lock(&self.waiting).drain() {
            let _ = waiting.reply.send(CodeAnswer::Decline);
        }
    }

    pub(super) fn begin_turn(&self) -> u32 {
        let mut turn = lock(&self.turn);
        *turn += 1;
        lock(&self.result_files).clear();
        self.visual_revision.store(0, Ordering::Release);
        *turn
    }

    /// Project-relative paths written through the helper’s file tools this turn.
    pub(super) fn result_paths(&self) -> Vec<String> {
        lock(&self.result_files).iter().cloned().collect()
    }

    pub(super) fn wrote_result(&self, path: &str) {
        lock(&self.result_files).insert(path.to_owned());
        if super::preview::visual_path(path) {
            self.visual_revision.fetch_add(1, Ordering::Release);
        }
    }

    pub(super) fn result_trees(&self) -> Option<(String, String)> {
        let turn = *lock(&self.turn);
        self.restore_spans(turn).ok()?.pop()
    }

    /// Whether the current turn changed files that Undo can restore.
    pub(super) fn undoable(&self) -> bool {
        let turn = *lock(&self.turn);
        lock(&self.checkpoints).turns().last() == Some(turn)
    }
}

/// The tools' view of one session for one turn.
pub(super) struct Access {
    pub(super) shared: Arc<Shared>,
    pub(super) files: Arc<dyn ProjectFiles>,
    pub(super) commands: Option<CommandHost>,
    pub(super) events: Events,
    pub(super) serial: Arc<AtomicU64>,
    /// The skills found for the current turn (see `skills::discover`).
    pub(super) skills: Mutex<Vec<CodeSkill>>,
    pub(super) skill_files: Option<Arc<dyn SkillFiles>>,
    /// How `webfetch` reaches the web; `None` where no HTTP client could be built.
    pub(super) web: Option<Arc<dyn sovra_adk::WebFetchTransport>>,
    pub(super) search: Option<sovra_adk::SearchClient>,
    /// The app's web switch governs Code search and page-reading aliases alike.
    pub(super) web_enabled: Arc<AtomicBool>,
    /// The project's formatter setting; runs after each edit or write when on.
    pub(super) formatters: Arc<super::formatter::Formatters>,
    /// Saves long results whole and gives the helper the start; `None` in tests.
    pub(super) output: Option<Arc<super::tool_output::ToolOutput>>,
    /// Reaches connected services (MCP); `None` when none can be called.
    pub(super) remote: Option<Arc<dyn sovra_core::mcp::RemoteToolCaller>>,
    /// What Sovra remembers; `None` when memory is off or unavailable.
    pub(super) knowledge: Option<super::knowledge::ProjectKnowledge>,
    /// The way to the project's other agents; `None` for a subagent.
    pub(super) talk: Option<super::agents::Talk>,
    /// Runs background commands as owned tasks.
    pub(super) spawner: tokio::runtime::Handle,
    /// Call ids whose command moved to the background, so the row stays running.
    pub(super) in_background: Mutex<std::collections::HashSet<String>>,
    /// The agent a subagent runs as; `None` for the session's own helper.
    pub(super) agent: Option<ResolvedAgent>,
    /// Hands out a harness for an agent that names its own model; `None` in tests.
    pub(super) models: Option<crate::models::HarnessSource>,
    /// Runs subagents for this session's helper; never set on a subagent.
    pub(super) harness: Mutex<Option<sovra_adk::AdkHarness>>,
}

impl std::fmt::Debug for Access {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Access")
            .field("session_id", &self.shared.session_id)
            .finish_non_exhaustive()
    }
}

/// A file change worked out before it is approved, so the card shows the diff.
struct Prepared {
    path: String,
    /// The file before the change, for the diff after a formatter reshapes it.
    before: Option<String>,
    content: String,
    change: FileChange,
}

/// How a call waits for its command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wait {
    /// Return at once; the result arrives as a background notice.
    Not,
    /// Wait this long, then let the command carry on in the background.
    Until(Duration),
    /// Wait until the command ends (it is stopped at its own limit).
    ToTheEnd,
}

/// Foreground commands belong to the waiting tool future. Dropping that future
/// (Stop, model cancellation, subagent cancellation) must also drop the process.
struct ForegroundCommand(Option<tokio::task::AbortHandle>);

impl Drop for ForegroundCommand {
    fn drop(&mut self) {
        if let Some(task) = &self.0 {
            task.abort();
        }
    }
}

/// Where one command runs and how long it may take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CommandPlan {
    background: bool,
    /// When the command itself is stopped.
    limit: Duration,
    wait: Wait,
}

impl CommandPlan {
    /// A command the helper starts in the background (a dev server, a watcher) keeps
    /// the long bound, as does a foreground one that moves there: the per-call timeout
    /// only says how long the helper waits, never when a server is killed. A subagent
    /// finishes its work inside its own turn, so its commands never go to the
    /// background: they run in front and stop at their timeout.
    fn new(background: bool, subagent: bool, timeout_secs: u64) -> Self {
        let timeout = Duration::from_secs(timeout_secs);
        match (subagent, background) {
            (true, _) => Self {
                background: false,
                limit: timeout,
                wait: Wait::ToTheEnd,
            },
            (false, true) => Self {
                background: true,
                limit: BACKGROUND_LIMIT,
                wait: Wait::Not,
            },
            (false, false) => Self {
                background: false,
                limit: BACKGROUND_LIMIT,
                wait: Wait::Until(timeout),
            },
        }
    }
}

/// Removes a waiting card if the turn is dropped (Stop) while it waits.
struct WaitGuard<'a> {
    shared: &'a Shared,
    call_id: String,
}

impl Drop for WaitGuard<'_> {
    fn drop(&mut self) {
        lock(&self.shared.waiting).remove(&self.call_id);
    }
}

/// Removes a waiting question card if the turn is dropped while it waits.
struct QuestionGuard<'a> {
    shared: &'a Shared,
    call_id: String,
}

impl Drop for QuestionGuard<'_> {
    fn drop(&mut self) {
        lock(&self.shared.questions).remove(&self.call_id);
    }
}

fn kind(request: &CodeToolRequest) -> CallKind {
    match request {
        CodeToolRequest::Read { .. }
        | CodeToolRequest::List { .. }
        | CodeToolRequest::Glob { .. }
        | CodeToolRequest::Grep { .. }
        | CodeToolRequest::WebFetch(_)
        | CodeToolRequest::WebSearch { .. }
        | CodeToolRequest::Skill { .. }
        | CodeToolRequest::Knowledge { .. }
        | CodeToolRequest::ListAgents
        | CodeToolRequest::MessageAgent { .. }
        | CodeToolRequest::Question { .. } => CallKind::Look,
        CodeToolRequest::Subagent(_) => CallKind::Subagent,
        CodeToolRequest::Edit { .. }
        | CodeToolRequest::Write { .. }
        | CodeToolRequest::Patch { .. } => CallKind::Change,
        CodeToolRequest::Command { .. } => CallKind::Command,
        CodeToolRequest::Todo { .. } => CallKind::Todos,
        CodeToolRequest::Connected { .. } | CodeToolRequest::ServiceResource { .. } => {
            CallKind::Service
        }
    }
}

/// Why Sovra asks about a step, in the person's own terms: what they chose, not
/// "your permission mode".
pub(super) fn ask_note(reason: AskReason, mode: PermissionMode) -> String {
    sovra_core::code::plain::ask_why(reason, mode)
}

/// Why a step was refused, in the words both the pane and the agent see.
pub(super) fn deny_note(reason: DenyReason) -> &'static str {
    match reason {
        DenyReason::Rule => "Not allowed: one of your Never-allow rules blocks this.",
        DenyReason::PlanMode => {
            "Plan mode doesn't change files. Approve the plan by switching to another mode."
        }
        DenyReason::Catastrophic(Catastrophe::Secrets) => {
            "Not allowed: this would read or send where passwords and keys are kept."
        }
        DenyReason::Catastrophic(Catastrophe::WipesFolder) => {
            "Not allowed: this could delete or overwrite your home folder, the whole disk or a system folder."
        }
        DenyReason::Catastrophic(Catastrophe::FormatsDisk) => {
            "Not allowed: this would erase a disk."
        }
    }
}

pub(super) async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, ProjectFileError> + Send + 'static,
) -> Result<T, String> {
    blocking_typed(work)
        .await?
        .map_err(|error| error.to_string())
}

/// Like [`blocking`], keeping the file error so a caller can answer a missing file
/// or a folder differently.
pub(super) async fn blocking_typed<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, ProjectFileError> + Send + 'static,
) -> Result<Result<T, ProjectFileError>, String> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| "The file operation stopped unexpectedly.".to_owned())
}

/// Most of a nested instruction file the helper is shown in one read.
const MAX_NESTED_INSTRUCTION_BYTES: usize = 64 * 1024;

fn clamp_instruction(text: &str) -> String {
    if text.len() <= MAX_NESTED_INSTRUCTION_BYTES {
        return text.trim_end().to_owned();
    }
    let mut end = MAX_NESTED_INSTRUCTION_BYTES;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n(cut at 64 KiB)", &text[..end])
}

fn folder_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

/// `OpenCode`'s answer to a read of a missing file: a sibling that differs only in
/// look-alike characters is read instead; otherwise the error lists up to three
/// names the helper probably meant.
async fn read_missing(
    files: Arc<dyn ProjectFiles>,
    root: String,
    path: String,
    offset: usize,
    limit: usize,
    rules: PermissionSet,
    context: CheckContext,
) -> Result<String, String> {
    let (folder, name) = match path.rsplit_once('/') {
        Some((folder, name)) => (folder.to_owned(), name.to_owned()),
        None => (String::new(), path.clone()),
    };
    let listed = {
        let (files, root, folder) = (Arc::clone(&files), root.clone(), folder.clone());
        blocking_typed(move || files.list(&root, &folder)).await?
    };
    let Ok(mut found) = listed else {
        return Err(not_found_message(&path, &[]));
    };
    // A corrected spelling is a different resource, not an extension of the
    // original approval. Hide denied/ask-only names from suggestions as well.
    found
        .items
        .retain(|entry| readable(&rules, context, &entry.path));
    let names: Vec<&str> = found
        .items
        .iter()
        .map(|entry| entry.path.rsplit('/').next().unwrap_or(&entry.path))
        .collect();
    let in_folder = |name: &str| {
        if folder.is_empty() {
            name.to_owned()
        } else {
            format!("{folder}/{name}")
        }
    };
    if let Some(alternate) = alternate_name(&names, &name) {
        let alternate = in_folder(alternate);
        let text = {
            let (files, root, alternate) = (files, root, alternate.clone());
            blocking_typed(move || files.read_text(&root, &alternate)).await?
        };
        if let Ok(text) = text {
            return Ok(format!(
                "(read {alternate}; the name differs only in look-alike characters)\n{}",
                number_lines(&text, offset, limit)
            ));
        }
    }
    let suggestions: Vec<String> = did_you_mean(&names, &name)
        .iter()
        .map(|suggestion| in_folder(suggestion))
        .collect();
    Err(not_found_message(&path, &suggestions))
}

impl Access {
    /// The rules this helper's calls are checked against.
    pub(super) fn rules(&self) -> PermissionSet {
        match &self.agent {
            Some(agent) => self.shared.rules_for(agent),
            None => lock(&self.shared.rules).clone(),
        }
    }

    /// The project's own subagents this helper may hand work to, for its
    /// instructions; `None` when there are none or its rules deny each of them.
    pub(super) fn subagent_guidance(&self) -> Option<String> {
        let rules = self.rules();
        let context = self.context();
        self.shared.registry().extra_subagents(|id| {
            let action = ToolAction::Tool {
                action: "subagent".to_owned(),
                resource: id.to_owned(),
                read_only: true,
            };
            !matches!(
                sovra_core::code::decide(&rules, &action, context),
                Decision::Deny(_)
            )
        })
    }

    /// Lets this session's helper start subagents on `harness`'s model.
    pub(super) fn set_harness(&self, harness: sovra_adk::AdkHarness) {
        *lock(&self.harness) = Some(harness);
    }

    /// Runs a subagent to completion through a copy of this access pinned to its
    /// agent. It shares the session's approval cards, checkpoints and transcript,
    /// so its edits ask (or not) by the parent's mode and Undo covers them.
    async fn subagent(&self, task: &SubagentRequest) -> Result<String, String> {
        if self.agent.is_some() {
            return Err("A subagent can't start another subagent.".to_owned());
        }
        let agent = lock(&self.shared.agents).subagent(&task.agent)?.clone();
        let parent = lock(&self.harness)
            .clone()
            .ok_or("No AI model is ready to run a subagent yet.")?;
        let harness = match (&agent.model, &self.models) {
            (Some(model), Some(models)) => {
                let reference = sovra_core::code::agent_registry::model_text(model);
                let resolved = match models.configured_code_model(reference.clone()).await {
                    Ok(key) => {
                        models
                            .harness(Some(key), sovra_core::ai_tiers::ThinkingLevel::default())
                            .await
                    }
                    Err(error) => Err(error),
                };
                // The helper's own model still does the work; the conversation says why.
                resolved.unwrap_or_else(|error| {
                    tracing::warn!(agent = %agent.id, %reference, %error, "subagent model unavailable");
                    parent.clone()
                })
            }
            _ => parent,
        };
        let parent_skills = lock(&self.skills).clone();
        let child = Arc::new(Self {
            shared: Arc::clone(&self.shared),
            files: Arc::clone(&self.files),
            commands: self.commands.clone(),
            events: self.events.clone(),
            serial: Arc::clone(&self.serial),
            skills: Mutex::new(Vec::new()),
            skill_files: self.skill_files.clone(),
            web: self.web.clone(),
            search: self.search.clone(),
            web_enabled: Arc::clone(&self.web_enabled),
            formatters: Arc::clone(&self.formatters),
            output: self.output.clone(),
            // Subagents work on the project only; connected services stay with the
            // session's own helper.
            remote: None,
            // A child may read memory too; it is read-only.
            knowledge: self.knowledge.clone(),
            talk: None,
            agent: Some(agent.clone()),
            models: None,
            harness: Mutex::new(None),
            spawner: self.spawner.clone(),
            in_background: Mutex::new(std::collections::HashSet::new()),
        });
        // The child follows the project's instructions and may load the same skills,
        // each as its own rules allow, as `OpenCode`'s child sessions do.
        let skills = child.set_skills(parent_skills);
        let mut instructions = lock(&self.shared.instructions).clone();
        if let Some(system) = &agent.system {
            instructions.push(sovra_core::code::ProjectInstruction {
                path: format!("Agent file for {}", agent.id),
                text: system.clone(),
            });
        }
        let number = self.serial.fetch_add(1, Ordering::Relaxed);
        let child_session = format!(
            "{}-{}-{number}",
            self.shared.session_id,
            agent.id.replace(['/', '.'], "-")
        );
        let helper = harness.code_helper(&child_session, child as Arc<dyn ProjectAccess>);
        // The child's own words aren't streamed; the parent reads its final report.
        // They are read and dropped as they come, so a long child holds none of them.
        let (sink, unread) = async_channel::bounded(64);
        let turn = sovra_adk::CodeTurn {
            goal: None,
            prompt: task.prompt.clone(),
            mode: *lock(&self.shared.mode),
            instructions,
            search: None,
            device: None,
            language: None,
            skills,
            agents: None,
            max_steps: agent.steps,
            tools_off: false,
            images: Vec::new(),
            remote_tools: Vec::new(),
        };
        let run = helper.run_turn(&turn, &sink);
        tokio::pin!(run);
        let report = tokio::select! {
            report = &mut run => report,
            // Never finishes first: `sink` stays open until the turn ends.
            () = async { while unread.recv().await.is_ok() {} } => run.await,
        }?;
        Ok(subagent::result_text(task, &report))
    }

    /// Keeps this turn's skills and returns the guidance listing those the model may
    /// load (`None` when there are none, so the prompt doesn't mention skills).
    pub(super) fn set_skills(&self, found: Vec<CodeSkill>) -> Option<String> {
        let rules = self.rules();
        let context = self.context();
        let denied = |id: &str| {
            let action = ToolAction::Tool {
                action: "skill".to_owned(),
                resource: id.to_owned(),
                read_only: true,
            };
            matches!(
                sovra_core::code::decide(&rules, &action, context),
                Decision::Deny(_)
            )
        };
        let guidance = {
            let listed = skills::listed(&found, denied);
            (!listed.is_empty()).then(|| skills::guidance(&listed))
        };
        *lock(&self.skills) = found;
        guidance
    }

    /// The file this step would change that another agent is changing right now in
    /// this same folder, with who has it (`sovra_core::code::board`). A subagent
    /// works in its session's name, so its session's own files are never held
    /// from it.
    fn held_by_another(&self, call: &CodeCall) -> Option<sovra_core::code::board::Held> {
        let mut paths = call.changes().map(|change| change.path.as_str()).peekable();
        paths.peek()?;
        self.events
            .with_board(|board| board.held_by_another(&self.shared.session_id, paths))
    }

    fn emit(&self, event: CodeEvent) {
        // Unbounded: never blocks, safe from drop paths.
        let _ = self.events.try_send(Event::Code(event));
    }

    fn show(&self, call: &CodeCall) {
        self.emit(CodeEvent::Call {
            session_id: self.shared.session_id.clone(),
            call: call.clone(),
        });
    }

    pub(super) fn context(&self) -> CheckContext {
        CheckContext {
            mode: *lock(&self.shared.mode),
            sandboxed: false,
            os: self
                .commands
                .as_ref()
                .map_or_else(HostOs::current, CommandHost::os),
        }
    }

    /// Works out an edit or write without touching the file.
    async fn prepare(&self, request: &CodeToolRequest) -> Result<Option<Prepared>, String> {
        let (path, edit) = match request {
            CodeToolRequest::Edit {
                path,
                old,
                new,
                replace_all,
            } => (path.clone(), Some((old.clone(), new.clone(), *replace_all))),
            CodeToolRequest::Write { path, .. } => (path.clone(), None),
            _ => return Ok(None),
        };
        let files = Arc::clone(&self.files);
        let root = self.shared.root.clone();
        let relative = path.clone();
        let before = blocking(move || match files.read_text(&root, &relative) {
            Ok(text) => Ok(Some(text)),
            Err(ProjectFileError::NotFound(_)) => Ok(None),
            Err(error) => Err(error),
        })
        .await?;
        let content = match (request, edit) {
            (CodeToolRequest::Write { content, .. }, _) => {
                if before
                    .as_deref()
                    .is_some_and(|text| text.starts_with('\u{feff}'))
                    && !content.starts_with('\u{feff}')
                {
                    format!("\u{feff}{content}")
                } else {
                    content.clone()
                }
            }
            (_, Some((old, new, replace_all))) => {
                let current = before
                    .as_deref()
                    .ok_or_else(|| format!("{path} doesn't exist. Use write_file to create it."))?;
                apply_edit(current, &old, &new, replace_all).map_err(|error| {
                    let can_read = sovra_core::code::decide(
                        &self.rules(),
                        &ToolAction::Read(sovra_core::code::resolve(&self.shared.root, &path)),
                        self.context(),
                    ) == Decision::Allow;
                    match error {
                        sovra_core::code::EditError::NotFound { .. } if !can_read => {
                            sovra_core::code::EditError::NotFound { closest: None }.to_string()
                        }
                        other => other.to_string(),
                    }
                })?
            }
            _ => return Ok(None),
        };
        let change = FileChange::between(&path, before.as_deref(), &content);
        Ok(Some(Prepared {
            path,
            before,
            content,
            change,
        }))
    }

    async fn wait_for_answer(
        &self,
        call: &mut CodeCall,
        proposal: Option<RuleTarget>,
        actions: Vec<ToolAction>,
    ) -> CodeAnswer {
        let (reply, decision) = oneshot::channel();
        let recheck = (!actions.is_empty()).then(|| Recheck {
            actions,
            agent: self.agent.clone(),
            os: self.context().os,
        });
        lock(&self.shared.waiting).insert(
            call.call_id.clone(),
            Waiting {
                reply,
                proposal,
                recheck,
            },
        );
        let _guard = WaitGuard {
            shared: &self.shared,
            call_id: call.call_id.clone(),
        };
        self.show(call);
        decision.await.unwrap_or(CodeAnswer::Decline)
    }

    async fn run(
        &self,
        request: CodeToolRequest,
        call: &mut CodeCall,
        prepared: Option<Prepared>,
        patch: Option<Vec<super::patch::PatchFile>>,
    ) -> Result<String, String> {
        let root = self.shared.root.clone();
        let files = Arc::clone(&self.files);
        let rules = self.rules();
        let context = self.context();
        let visible = move |path: &str| readable(&rules, context, path);
        match request {
            CodeToolRequest::Read {
                path,
                offset,
                limit,
            } => {
                if let Some((id, subpath)) = skills::parse_skill_uri(&path) {
                    let skill = lock(&self.skills)
                        .iter()
                        .find(|skill| skill.id == id)
                        .cloned()
                        .ok_or_else(|| {
                            format!("Unable to load skill {id}: no skill has that id.")
                        })?;
                    let Some(rel) = subpath else {
                        return Ok(number_lines(&skill.content, offset, limit));
                    };
                    let dir = Path::new(&skill.path)
                        .parent()
                        .ok_or_else(|| format!("Skill {id} has no directory."))?
                        .to_string_lossy()
                        .into_owned();
                    let rel = rel.to_owned();
                    let text = blocking_typed(move || files.read_text(&dir, &rel))
                        .await?
                        .map_err(|error| error.to_string())?;
                    return Ok(number_lines(&text, offset, limit));
                }
                if let Some((output_root, output_name)) = self
                    .output
                    .as_ref()
                    .and_then(|output| output.read_location(&path))
                {
                    let text =
                        blocking(move || files.read_text(&output_root, &output_name)).await?;
                    return Ok(number_lines(&text, offset, limit));
                }
                let read = {
                    let (files, root, path) = (Arc::clone(&files), root.clone(), path.clone());
                    blocking_typed(move || files.read_text(&root, &path)).await?
                };
                match read {
                    Ok(text) => {
                        let mut out = number_lines(&text, offset, limit);
                        out.push_str(&self.nested_instructions(folder_of(&path)).await);
                        Ok(out)
                    }
                    // Reading a folder lists it, paged like a file.
                    Err(ProjectFileError::IsFolder(_)) => {
                        let mut listed = {
                            let (files, root, path) =
                                (Arc::clone(&files), root.clone(), path.clone());
                            blocking(move || files.list(&root, &path)).await?
                        };
                        listed.items.retain(|entry| visible(&entry.path));
                        let mut out = format_listing(&listed, offset, limit);
                        out.push_str(&self.nested_instructions(&path).await);
                        Ok(out)
                    }
                    Err(ProjectFileError::NotFound(_)) => {
                        read_missing(files, root, path, offset, limit, self.rules(), context).await
                    }
                    Err(error) => Err(error.to_string()),
                }
            }
            CodeToolRequest::List { path } => {
                let mut listed = {
                    let (files, root, path) = (Arc::clone(&files), root.clone(), path.clone());
                    blocking(move || files.list(&root, &path)).await?
                };
                listed.items.retain(|entry| visible(&entry.path));
                let mut out = format_listing(&listed, 1, DEFAULT_READ_LINES);
                out.push_str(&self.nested_instructions(&path).await);
                Ok(out)
            }
            CodeToolRequest::Glob {
                pattern,
                path,
                hidden,
                limit,
            } => {
                let patterns = glob_patterns(&pattern).map_err(|error| error.to_string())?;
                let folder = path.clone();
                let mut found =
                    blocking(move || files.glob(&root, &folder, &patterns, &visible)).await?;
                if !hidden {
                    // Hidden below the folder asked for; a hidden folder asked for by name
                    // is searched.
                    let prefix = path.trim_matches('/');
                    found.items.retain(|found| {
                        let below = found
                            .strip_prefix(prefix)
                            .map_or(found.as_str(), |rest| rest.trim_start_matches('/'));
                        !sovra_core::code::is_hidden(below)
                    });
                }
                Ok(format_glob(&found, limit))
            }
            CodeToolRequest::Grep {
                pattern,
                path,
                include,
                literal,
                case_sensitive,
                limit,
            } => {
                let pattern = sovra_core::code::search_regex(&pattern, literal, case_sensitive);
                let include = match include {
                    Some(glob) => glob_patterns(&glob).map_err(|error| error.to_string())?,
                    None => Vec::new(),
                };
                let found =
                    blocking(move || files.grep(&root, &path, &pattern, &include, &visible))
                        .await?;
                Ok(format_grep(&found, limit))
            }
            CodeToolRequest::Edit { .. } | CodeToolRequest::Write { .. } => {
                let prepared = prepared.ok_or("The change could not be prepared.")?;
                let turn = *lock(&self.shared.turn);
                let checkpoint = self.shared.snapshots.load(Ordering::Relaxed);
                let (relative, content, expected) = (
                    prepared.path.clone(),
                    prepared.content,
                    prepared.before.clone(),
                );
                let before = {
                    let (files, root) = (Arc::clone(&files), root.clone());
                    blocking(move || {
                        files.write_text_checked(
                            &root,
                            &relative,
                            expected.as_deref(),
                            &content,
                            checkpoint,
                        )
                    })
                    .await?
                };
                self.shared.wrote_result(&prepared.path);
                if let Some(before) = before {
                    lock(&self.shared.checkpoints).record(turn, &prepared.path, before);
                }
                let mut change = prepared.change;
                // OpenCode formats the file right after writing it; the change the
                // developer reviews is the formatted result.
                if self.formatters.enabled()
                    && self
                        .formatters
                        .format(Path::new(&root), &prepared.path)
                        .await
                {
                    let relative = prepared.path.clone();
                    if let Ok(Ok(after)) =
                        blocking_typed(move || files.read_text(&root, &relative)).await
                    {
                        change =
                            FileChange::between(&prepared.path, prepared.before.as_deref(), &after);
                    }
                }
                let summary = format!(
                    "{} {}: +{} −{}",
                    if change.created { "Created" } else { "Updated" },
                    change.path,
                    change.added,
                    change.removed
                );
                call.change = Some(change);
                Ok(summary)
            }
            CodeToolRequest::Patch { .. } => {
                let patch = patch.ok_or("The patch could not be prepared.")?;
                self.apply_patch(patch, call).await
            }
            CodeToolRequest::Command {
                command,
                timeout_secs,
                background,
                workdir,
                ..
            } => {
                self.command(&command, timeout_secs, background, &workdir, call)
                    .await
            }
            CodeToolRequest::Todo { .. } => Ok(String::new()),
            // `call` answers questions on their card before anything runs.
            CodeToolRequest::Question { .. } => {
                Err("Questions are answered on their card.".to_owned())
            }
            CodeToolRequest::Subagent(task) => self.subagent(&task).await,
            CodeToolRequest::WebFetch(fetch) => self.fetch(&fetch).await,
            CodeToolRequest::WebSearch { queries } => {
                self.check_web_enabled()?;
                let search = self.search.as_ref().ok_or("Web search is unavailable.")?;
                let report = search.search_only(queries).await?;
                serde_json::to_string(&report)
                    .map_err(|error| format!("Could not format search results: {error}"))
            }
            CodeToolRequest::Skill { id } => self.skill(&id).await,
            CodeToolRequest::Knowledge { query, limit } => self.knowledge(&query, limit).await,
            CodeToolRequest::ListAgents => Ok(self.talk()?.list()),
            CodeToolRequest::MessageAgent { agent, message } => {
                self.talk()?.tell(agent, message).await
            }
            CodeToolRequest::Connected {
                service_id,
                tool,
                arguments,
                ..
            } => self.connected(service_id, tool, arguments).await,
            CodeToolRequest::ServiceResource {
                service_id, uri, ..
            } => {
                let remote = self
                    .remote
                    .clone()
                    .ok_or("Connected services aren't available in this session.")?;
                remote
                    .request(sovra_core::mcp::RemoteRequest {
                        service_id,
                        session_id: self.shared.session_id.clone(),
                        request: match uri {
                            Some(uri) => sovra_core::mcp::ServiceRequest::ReadResource { uri },
                            None => sovra_core::mcp::ServiceRequest::ListResources,
                        },
                    })
                    .await
                    .map(|reply| reply.text)
            }
        }
    }

    /// `AGENTS.md` (or, failing that, `CLAUDE.md`) files between `folder` and the
    /// project root, exclusive, that the helper hasn't seen this session, rendered the
    /// way `OpenCode` injects them after a read. Files a rule hides from reads stay
    /// hidden. Empty when there is nothing new.
    async fn nested_instructions(&self, folder: &str) -> String {
        let folder = folder.trim_matches('/');
        if folder.is_empty() {
            return String::new();
        }
        let rules = lock(&self.shared.rules).clone();
        let context = self.context();
        let mut out = String::new();
        let mut dir = Some(folder);
        while let Some(current) = dir {
            for name in ["AGENTS.md", "CLAUDE.md"] {
                let relative = format!("{current}/{name}");
                if !readable(&rules, context, &relative) {
                    continue;
                }
                if lock(&self.shared.shown_instructions).contains(&relative) {
                    break;
                }
                let read = {
                    let (files, root, relative) = (
                        Arc::clone(&self.files),
                        self.shared.root.clone(),
                        relative.clone(),
                    );
                    blocking_typed(move || files.read_text(&root, &relative)).await
                };
                let Ok(Ok(text)) = read else {
                    continue;
                };
                lock(&self.shared.shown_instructions).insert(relative.clone());
                let _ = write!(
                    out,
                    "\n\nNew instructions apply from {relative}:\n{}",
                    clamp_instruction(&text)
                );
                // Per folder, CLAUDE.md is only a fallback for a missing AGENTS.md.
                break;
            }
            dir = current.rsplit_once('/').map(|(parent, _)| parent);
        }
        out
    }

    /// Calls one tool of a connected service on this session's behalf. The reply is
    /// the service's own text; cards and rules were checked before this runs.
    async fn connected(
        &self,
        service_id: String,
        tool: String,
        arguments: serde_json::Value,
    ) -> Result<String, String> {
        let remote = self
            .remote
            .clone()
            .ok_or("Connected services aren't available in this session.")?;
        let output = remote
            .call(sovra_core::mcp::RemoteCall {
                service_id,
                tool,
                arguments,
                session_id: self.shared.session_id.clone(),
            })
            .await?;
        Ok(output.text)
    }

    /// Shows the question card and waits for the developer.
    async fn ask(&self, call: &mut CodeCall, questions: Vec<QuestionPrompt>) -> CodeToolOutcome {
        if let Err(message) = question::validate(&questions) {
            call.state = CallState::Failed;
            call.note = Some(message.clone());
            self.show(call);
            return CodeToolOutcome::Failed(message);
        }
        let (sender, reply) = oneshot::channel();
        lock(&self.shared.questions).insert(call.call_id.clone(), (sender, questions.clone()));
        let _guard = QuestionGuard {
            shared: &self.shared,
            call_id: call.call_id.clone(),
        };
        // The row stays Running: the card, not an approval, is what waits. Headless
        // runs and the UI answer `CodeEvent::Question`, never this row.
        call.state = CallState::Running;
        self.show(call);
        let event = |questions| CodeEvent::Question {
            session_id: self.shared.session_id.clone(),
            call_id: call.call_id.clone(),
            questions,
        };
        self.emit(event(Some(questions.clone())));
        let reply = reply
            .await
            .unwrap_or(QuestionReply::Dismissed { note: None });
        self.emit(event(None));
        let outcome = match reply {
            QuestionReply::Answered(answers) => {
                let content = question::model_content(&questions, &answers);
                call.state = CallState::Done;
                call.output.clone_from(&content);
                CodeToolOutcome::Done(content)
            }
            QuestionReply::Dismissed { note: Some(note) } => {
                call.state = CallState::Declined;
                call.note = Some(note.clone());
                CodeToolOutcome::Instead(note)
            }
            QuestionReply::Dismissed { note: None } => {
                call.state = CallState::Declined;
                CodeToolOutcome::Declined
            }
        };
        self.show(call);
        outcome
    }

    /// Fetches a page. Each redirect target is checked against the rules first; a
    /// rule that asks doesn't stop a redirect, only one that denies, as `OpenCode`.
    async fn fetch(&self, fetch: &WebFetchRequest) -> Result<String, String> {
        self.check_web_enabled()?;
        let web = self
            .web
            .clone()
            .ok_or("Web pages can't be fetched on this computer.")?;
        let allowed = |next: &str| {
            self.check_web_enabled()?;
            let action = ToolAction::Tool {
                action: "webfetch".to_owned(),
                resource: next.to_owned(),
                read_only: true,
            };
            match sovra_core::code::decide(&self.rules(), &action, self.context()) {
                Decision::Deny(_) => Err(format!("A rule blocks fetching {next}.")),
                Decision::Allow | Decision::Ask(_) => Ok(()),
            }
        };
        let page =
            tokio::time::timeout(fetch.timeout, sovra_adk::web_fetch(&*web, fetch, &allowed))
                .await
                .map_err(|_| format!("Unable to fetch {}: Request timed out", fetch.url))?
                .map_err(|error| format!("Unable to fetch {}: {error}", fetch.url))?;
        Ok(page.output)
    }

    fn check_web_enabled(&self) -> Result<(), String> {
        if self.web_enabled.load(Ordering::Relaxed) {
            Ok(())
        } else {
            Err("Web access is off. Turn on Web search to search or read web pages in Code.".into())
        }
    }

    /// A skill's instructions, its folder and a sample of its files.
    async fn skill(&self, id: &str) -> Result<String, String> {
        let skill = lock(&self.skills)
            .iter()
            .find(|skill| skill.id == id)
            .cloned()
            .ok_or_else(|| format!("Unable to load skill {id}: no skill has that id."))?;
        let files = match self.skill_files.clone() {
            Some(finder) => {
                let looked_up = skill.clone();
                tokio::task::spawn_blocking(move || finder.sample_files(&looked_up))
                    .await
                    .unwrap_or_default()
            }
            None => Vec::new(),
        };
        Ok(skills::model_output(&skill, &files))
    }

    /// What Sovra remembers about `query`, searched as chat searches it.
    fn talk(&self) -> Result<&super::agents::Talk, String> {
        self.talk
            .as_ref()
            .ok_or_else(|| "Other agents can't be reached from here.".to_owned())
    }

    async fn knowledge(&self, query: &str, limit: usize) -> Result<String, String> {
        match &self.knowledge {
            Some(knowledge) => knowledge.search(query, limit).await,
            None => Err("Sovra's memory isn't available in this session.".into()),
        }
    }

    async fn command(
        &self,
        command: &str,
        timeout_secs: u64,
        background: bool,
        workdir: &str,
        call: &mut CodeCall,
    ) -> Result<String, String> {
        // The folder was checked as a change of folder when the call was decided,
        // which says whether it may be used, not whether it is there. A model often
        // names its own folder again, relative to somewhere else
        // (`.sovra/worktrees/<its copy>`); started there the shell would fail with
        // an error that blames the shell, so the model is told what to fix instead.
        let mut dir = PathBuf::from(&self.shared.root);
        if !workdir.trim().is_empty() {
            dir.push(workdir.trim());
            if !tokio::fs::metadata(&dir)
                .await
                .is_ok_and(|found| found.is_dir())
            {
                return Err(missing_workdir(workdir.trim(), &self.shared.root));
            }
        }
        let host = self
            .commands
            .clone()
            .ok_or("Commands aren't available on this computer.")?;
        let plan = CommandPlan::new(background, self.agent.is_some(), timeout_secs);
        let background = plan.background;
        let (done_tx, done_rx) = oneshot::channel::<(CallStatus, String)>();
        // Close before spawning an immediate background command, so a very fast
        // result always takes the background completion path.
        let done_rx = if matches!(plan.wait, Wait::Not) {
            drop(done_rx);
            None
        } else {
            Some(done_rx)
        };
        let in_background = Arc::new(AtomicBool::new(background));
        let job = Job {
            host,
            command: command.to_owned(),
            dir,
            limit: plan.limit,
            background: Arc::clone(&in_background),
            row: call.clone(),
            events: self.events.clone(),
            shared: Arc::clone(&self.shared),
        };
        self.shared.active_jobs.fetch_add(1, Ordering::AcqRel);
        // Captured before spawn so cancellation before the first poll also releases
        // ownership. Wake only after output and background notices are published.
        let completion = JobCompletion(Arc::clone(&self.shared));
        let task = self.spawner.spawn(async move {
            let _completion = completion;
            job.run(done_tx).await;
        });
        let mut foreground = ForegroundCommand((!background).then(|| task.abort_handle()));
        self.shared
            .add_job(call.call_id.clone(), command.to_owned(), task);
        let waited = match (plan.wait, done_rx) {
            (Wait::Not, _) | (_, None) => None,
            (Wait::Until(limit), Some(done_rx)) => tokio::time::timeout(limit, done_rx).await.ok(),
            (Wait::ToTheEnd, Some(done_rx)) => Some(done_rx.await),
        };
        match waited {
            Some(Ok((status, output))) => {
                call.output = output_tail(&output);
                finished_report(status, &output, call)
            }
            Some(Err(_)) => Err("The command stopped before it reported.".to_owned()),
            None => {
                // This is the explicit ownership transfer to the session. It is
                // reached only for requested background work or a wait timeout.
                foreground.0 = None;
                in_background.store(true, Ordering::Relaxed);
                lock(&self.in_background).insert(call.call_id.clone());
                call.note = Some(if background {
                    "Running in the background.".to_owned()
                } else {
                    format!("Still running after {timeout_secs} seconds; moved to the background.")
                });
                Ok(background_notice(&call.call_id, background, timeout_secs))
            }
        }
    }
}

/// How long a background command may run before it is stopped.
const BACKGROUND_LIMIT: Duration = Duration::from_hours(1);

/// What the helper reads when a command keeps running without it, in `OpenCode`'s
/// words so it doesn't poll.
fn background_notice(call_id: &str, asked: bool, timeout_secs: u64) -> String {
    let first = if asked {
        format!("Command moved to the background (job {call_id}).")
    } else {
        format!(
            "The command did not finish within its timeout of {timeout_secs} seconds and was moved to the background (job {call_id}). Do not start another copy while it is running."
        )
    };
    format!(
        "{first} You will be notified automatically when the command finishes, with its output.          Do not poll for completion: keep working on anything that does not depend on the          result, and if nothing else is left, end your response; you will be resumed when it          finishes."
    )
}

/// The tool result for a command that ran to its end.
fn finished_report(
    status: CallStatus,
    output: &str,
    call: &mut CodeCall,
) -> Result<String, String> {
    match status {
        CallStatus::Finished {
            exit_code: Some(0), ..
        } => Ok(format!("Exit code 0.\n{output}")),
        CallStatus::Finished { exit_code, .. } => {
            call.note = Some(match exit_code {
                Some(code) => format!("Exited with code {code}."),
                None => "Ended by a signal.".to_owned(),
            });
            Ok(format!(
                "Exit code {}.\n{output}",
                exit_code.map_or_else(|| "none (signal)".to_owned(), |c| c.to_string())
            ))
        }
        CallStatus::TimedOut { .. } => {
            call.note = Some("Stopped at its time limit.".to_owned());
            Ok(format!("Stopped at its time limit.\n{output}"))
        }
        CallStatus::FailedToStart { message } => Err(message),
        other => Err(format!("The command didn't finish ({other:?}).")),
    }
}

/// What a running command's row shows. Only the end of the output is kept,
/// however much the command prints and however long it runs (a background
/// command may log for an hour).
#[derive(Debug, Default)]
struct LiveOutput {
    tail: sovra_core::code::OutputTail,
}

impl LiveOutput {
    /// Adds finished `lines` and returns the row text, ending in the unfinished
    /// `partial` line. `partial` is not kept: the next update repeats or ends it.
    fn update(&mut self, lines: &[String], partial: &str) -> String {
        for line in lines {
            self.tail.push(line);
            self.tail.push("\n");
        }
        if partial.is_empty() {
            return self.tail.shown();
        }
        let mut with_partial = self.tail.clone();
        with_partial.push(partial);
        with_partial.shown()
    }
}

/// One command run as an owned task: streams output to its transcript row, settles
/// the row when it ends, hands the result to a waiting foreground call, and queues a
/// notice for the helper's next turn when nobody was waiting.
struct Job {
    host: CommandHost,
    command: String,
    dir: PathBuf,
    limit: Duration,
    background: Arc<AtomicBool>,
    row: CodeCall,
    events: Events,
    shared: Arc<Shared>,
}

struct JobCompletion(Arc<Shared>);

impl Drop for JobCompletion {
    fn drop(&mut self) {
        self.0.active_jobs.fetch_sub(1, Ordering::AcqRel);
        self.0.wake();
    }
}

impl Job {
    async fn run(mut self, done: oneshot::Sender<(CallStatus, String)>) {
        let (output_tx, output_rx) = async_channel::unbounded::<Event>();
        let (_stop, stop) = oneshot::channel();
        let session_id = self.shared.session_id.clone();
        let live = {
            let mut row = self.row.clone();
            let events = self.events.clone();
            let session_id = session_id.clone();
            let background = Arc::clone(&self.background);
            async move {
                let mut shown = LiveOutput::default();
                while let Ok(event) = output_rx.recv().await {
                    if let Event::Terminal(TerminalEvent::Output { lines, partial, .. }) = event {
                        row.output = shown.update(&lines, &partial);
                        row.state = if background.load(Ordering::Relaxed) {
                            CallState::Background
                        } else {
                            CallState::Running
                        };
                        let _ = events.try_send(Event::Code(CodeEvent::Call {
                            session_id: session_id.clone(),
                            call: row.clone(),
                        }));
                    }
                }
            }
        };
        let run = async {
            let result = self
                .host
                .run(
                    crate::terminal::CommandRun {
                        command: &self.command,
                        dir: &self.dir,
                        timeout: self.limit,
                        call_id: &self.row.call_id,
                        // Scripts can tell which Code session runs them, as OpenCode's
                        // OPENCODE_SESSION_ID lets them.
                        // The run's mark finds what is left if Sovra dies meanwhile.
                        extra_env: &std::iter::once((
                            std::ffi::OsString::from("SOVRA_CODE_SESSION_ID"),
                            std::ffi::OsString::from(session_id.as_str()),
                        ))
                        .chain(super::leftovers::mark(
                            self.events.records.run().as_ref(),
                            &session_id,
                        ))
                        .collect::<Vec<_>>(),
                    },
                    &output_tx,
                    stop,
                )
                .await;
            output_tx.close();
            result
        };
        let ((status, output), ()) = tokio::join!(run, live);
        // Nobody waiting means the command ran in the background: settle its row and
        // tell the helper next time it works.
        if let Err((status, output)) = done.send((status, output)) {
            self.row.output = output_tail(&output);
            let report = finished_report(status, &output, &mut self.row);
            self.row.state = match &report {
                Ok(_) if self.row.note.is_none() => CallState::Done,
                Ok(_) => CallState::Failed,
                Err(message) => {
                    self.row.note = Some(message.clone());
                    CallState::Failed
                }
            };
            let _ = self.events.try_send(Event::Code(CodeEvent::Call {
                session_id,
                call: self.row.clone(),
            }));
            let body = report.unwrap_or_else(|message| message);
            self.shared.push_notice(format!(
                "<background-result job=\"{}\" command=\"{}\">\n{}\n</background-result>",
                self.row.call_id,
                self.command.replace('"', "'"),
                output_tail(&body)
            ));
        }
    }
}

/// The prompt the model gets: finished background results first, then the request.
pub(super) fn with_notices(notices: &[String], prompt: String) -> String {
    if notices.is_empty() {
        return prompt;
    }
    let mut text = notices.join("\n\n");
    text.push_str("\n\n");
    text.push_str(&prompt);
    text
}

#[async_trait::async_trait]
impl ProjectAccess for Access {
    fn root(&self) -> &str {
        &self.shared.root
    }

    fn offers_subagents(&self) -> bool {
        self.agent.is_none()
    }

    fn plan_open(&self) -> usize {
        self.shared.plan_open.load(Ordering::Relaxed)
    }

    fn take_steering(&self) -> Vec<String> {
        if self.agent.is_some() {
            return Vec::new();
        }
        let steered = lock(&self.shared.inbox).take_steering();
        if !steered.is_empty() {
            // Shown where the helper read them, then the inbox without them.
            for prompt in &steered {
                let _ = self.events.try_send(Event::Code(CodeEvent::Steered {
                    session_id: self.shared.session_id.clone(),
                    prompt: prompt.clone(),
                }));
            }
            let _ = self.events.try_send(Event::Code(self.shared.inbox_event()));
        }
        steered
    }

    fn take_notes(&self) -> Vec<String> {
        if self.agent.is_some() {
            return Vec::new();
        }
        self.shared.take_notes()
    }

    async fn call(&self, call_id: &str, request: CodeToolRequest) -> CodeToolOutcome {
        // Model call ids repeat across turns ("call_0"), so make them unique.
        let serial = self.serial.fetch_add(1, Ordering::Relaxed);
        let mut call = CodeCall {
            request: None,
            more_changes: Vec::new(),
            call_id: format!(
                "{}-{serial}",
                if call_id.is_empty() { "call" } else { call_id }
            ),
            kind: kind(&request),
            summary: match &self.agent {
                Some(agent) => format!("{} · {}", agent.name, request.summary()),
                None => request.summary(),
            },
            state: CallState::Running,
            note: None,
            output: String::new(),
            change: None,
        };
        let actions = request.actions(&self.shared.root);
        let check = || {
            let rules = self.rules();
            let context = self.context();
            let mut result = (None, Decision::Allow);
            for action in &actions {
                let decision = self.shared.judge(&rules, action, context);
                if matches!(decision, Decision::Deny(_)) {
                    return (Some(action), decision);
                }
                if matches!(result.1, Decision::Allow) && matches!(decision, Decision::Ask(_)) {
                    result = (Some(action), decision);
                }
            }
            result
        };
        let (action, decision) = check();
        if let Decision::Deny(reason) = decision {
            call.state = CallState::Refused;
            call.note = Some(deny_note(reason).to_owned());
            self.show(&call);
            return CodeToolOutcome::Refused(deny_note(reason).to_owned());
        }
        if let CodeToolRequest::Question { questions } = request {
            return self.ask(&mut call, questions).await;
        }
        let prepared = match self.prepare(&request).await {
            Ok(prepared) => prepared,
            Err(message) => {
                call.state = CallState::Failed;
                call.note = Some(message.clone());
                self.show(&call);
                return CodeToolOutcome::Failed(message);
            }
        };
        let patch = match &request {
            CodeToolRequest::Patch { hunks } => match self.prepare_patch(hunks).await {
                Ok(files) => Some(files),
                Err(message) => {
                    let message = format!("patch verification failed: {message}");
                    call.state = CallState::Failed;
                    call.note = Some(message.clone());
                    self.show(&call);
                    return CodeToolOutcome::Failed(message);
                }
            },
            _ => None,
        };
        if let Some(files) = &patch {
            if files.is_empty() {
                call.state = CallState::Done;
                "No change: the files already have this content.".clone_into(&mut call.output);
                self.show(&call);
                return CodeToolOutcome::Done(call.output);
            }
            let mut changes = files.iter().map(|file| file.change.clone());
            call.change = changes.next();
            call.more_changes = changes.collect();
        }
        if let Some(prepared) = &prepared {
            if prepared.before.as_deref() == Some(prepared.content.as_str()) {
                call.state = CallState::Done;
                "No change: the file already has this content.".clone_into(&mut call.output);
                self.show(&call);
                return CodeToolOutcome::Done(call.output);
            }
            call.change = Some(prepared.change.clone());
        }
        // Two agents writing one file in the same folder would overwrite each
        // other. Checked before the person is asked, so nobody allows a change
        // that then cannot be made; and before this step is shown, so it never
        // counts as a file this agent is changing.
        if let Some(held) = self.held_by_another(&call) {
            call.state = CallState::Refused;
            call.note = Some(held.note());
            self.show(&call);
            return CodeToolOutcome::Refused(held.told());
        }
        if let Decision::Ask(reason) = decision {
            call.ask_about(&match &self.agent {
                Some(agent) => format!("{} · {}", agent.name, request.request()),
                None => request.request(),
            });
            call.note = Some(ask_note(reason, self.shared.mode()));
            let proposal = action.and_then(sovra_core::code::proposal);
            let answer = self
                .wait_for_answer(&mut call, proposal, actions.clone())
                .await;
            call.request = None;
            match answer {
                CodeAnswer::Decline => {
                    call.state = CallState::Declined;
                    call.note = None;
                    self.show(&call);
                    return CodeToolOutcome::Declined;
                }
                CodeAnswer::Instead(message) => {
                    call.state = CallState::Declined;
                    call.note = Some(message.clone());
                    self.show(&call);
                    return CodeToolOutcome::Instead(message);
                }
                CodeAnswer::Allow | CodeAnswer::AllowEdits | CodeAnswer::AllowAlways => {
                    call.note = None;
                }
            }
        }
        // Another agent may have taken the file while the card was open.
        if let Some(held) = self.held_by_another(&call) {
            call.state = CallState::Refused;
            call.note = Some(held.note());
            self.show(&call);
            return CodeToolOutcome::Refused(held.told());
        }
        // The policy may have changed while the card was open. A one-time
        // approval settles an ask, but can never override a newly configured deny.
        if let (_, Decision::Deny(reason)) = check() {
            call.state = CallState::Refused;
            call.note = Some(deny_note(reason).to_owned());
            self.show(&call);
            return CodeToolOutcome::Refused(deny_note(reason).to_owned());
        }
        if let CodeToolRequest::Todo { items } = &request {
            let outcome = match validate_todos(items) {
                Ok(()) => {
                    let open = items
                        .iter()
                        .filter(|item| {
                            matches!(
                                item.status,
                                sovra_core::code::TodoStatus::Pending
                                    | sovra_core::code::TodoStatus::InProgress
                            )
                        })
                        .count();
                    self.shared.plan_open.store(open, Ordering::Relaxed);
                    self.emit(CodeEvent::Todos {
                        session_id: self.shared.session_id.clone(),
                        items: items.clone(),
                    });
                    call.state = CallState::Done;
                    "Todo list updated.".clone_into(&mut call.output);
                    CodeToolOutcome::Done("Todo list updated.".to_owned())
                }
                Err(message) => {
                    call.state = CallState::Failed;
                    call.note = Some(message.clone());
                    CodeToolOutcome::Failed(message)
                }
            };
            self.show(&call);
            return outcome;
        }
        call.state = CallState::Running;
        self.show(&call);
        // Noted before it runs, so whatever happens next Sovra never says it did not.
        if can_change(call.kind) || matches!(decision, Decision::Ask(_)) {
            self.events
                .write_record_or_warn(&self.shared.session_id)
                .await;
        }
        // A picture or a PDF goes to the helper as media, as `OpenCode` reads them.
        if let CodeToolRequest::Read { path, .. } = &request
            && sovra_core::code::is_media_path(path)
        {
            let (files, root, relative) = (
                Arc::clone(&self.files),
                self.shared.root.clone(),
                path.clone(),
            );
            let outcome = match blocking(move || files.read_media(&root, &relative)).await {
                Ok(media) => {
                    call.state = CallState::Done;
                    call.output = output_tail(&media.text);
                    let text = match &self.output {
                        Some(output) => output.bound(media.text).await,
                        None => media.text,
                    };
                    CodeToolOutcome::Media {
                        text,
                        images: media.images,
                    }
                }
                Err(message) => {
                    call.state = CallState::Failed;
                    call.note = Some(message.clone());
                    CodeToolOutcome::Failed(message)
                }
            };
            self.show(&call);
            return outcome;
        }
        let outcome = match self.run(request, &mut call, prepared, patch).await {
            Ok(report) => {
                call.state = if lock(&self.in_background).remove(&call.call_id) {
                    CallState::Background
                } else {
                    CallState::Done
                };
                if call.kind == CallKind::Look {
                    call.output = output_tail(&report);
                } else if call.kind == CallKind::Subagent {
                    // The surrounding task marker is for the parent model.
                    call.output = output_tail(subagent::report_body(&report));
                }
                match &self.output {
                    Some(output) => CodeToolOutcome::Done(output.bound(report).await),
                    None => CodeToolOutcome::Done(report),
                }
            }
            Err(message) => {
                call.state = CallState::Failed;
                call.note = Some(message.clone());
                CodeToolOutcome::Failed(message)
            }
        };
        self.show(&call);
        outcome
    }
}

#[cfg(test)]
#[path = "turn_tests.rs"]
pub(super) mod tests;

/// What the model is told when the folder it asked a command to run in is not there.
fn missing_workdir(workdir: &str, root: &str) -> String {
    format!(
        "The folder \"{workdir}\" does not exist inside your working folder ({root}), so the command did not run. You already work in {root}: leave workdir empty to run there, or give a folder inside it."
    )
}
