//! Parallel deep-research team run.
//!
//! Always runs as an in-chat AG-UI board (waiting / working / done), researches
//! independent goals concurrently, then saves one Document artifact so the
//! transcript stays clean.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use adk_agent::LlmAgentBuilder;
use adk_core::{Content, EventTextDeltas};
use adk_runner::Runner;
use adk_session::{CreateRequest, InMemorySessionService, SessionService};
use async_channel::Sender;
use futures::StreamExt as _;
use sovra_core::artifacts::{ArtifactDraft, ArtifactKind, ArtifactSource};
use sovra_core::{
    AgUiEvent, AgUiWidget, ClarifyChip, DepthDecision, Event, LiveActivity, ParsedResearchGoal,
    ResearchBoard, ResearchDepth, ResearchFinding, ResearchGoalKind, ResearchGoalState,
    ResearchReportInput, assemble_research_document, decide_research_depth, finding_note,
    parse_research_plan, research_board_title, research_closing,
};

use crate::{AdkHarness, DEFAULT_USER_ID, extract_output};

/// One deep-research turn handed over by the runtime.
#[derive(Debug, Clone)]
pub struct DeepResearchTurn {
    pub session_id: String,
    pub run_id: String,
    pub prompt: String,
    /// A scheduled task or a chat on a linked phone service cannot click a choice.
    pub unattended: bool,
}

struct ResearchRun<'a> {
    harness: &'a AdkHarness,
    turn: &'a DeepResearchTurn,
    question: String,
    depth: ResearchDepth,
    events: &'a Sender<Event>,
    board: Mutex<ResearchBoard>,
    activity_id: String,
}

impl AdkHarness {
    /// Plan → parallel research goals → compose & save a Document. Streams only
    /// board snapshots, a closing note that includes the report, and the artifact card.
    ///
    /// An interactive question that does not already say how long the answer
    /// should be asks once and returns before any search or save.
    pub async fn run_deep_research(&self, turn: &DeepResearchTurn, events: &Sender<Event>) {
        let (question, depth) = match decide_research_depth(&turn.prompt, turn.unattended) {
            DepthDecision::Ask(ask) => {
                ask_for_depth(turn, events, &ask).await;
                return;
            }
            DepthDecision::Proceed { question, depth } => (question, depth),
        };
        let run = ResearchRun {
            harness: self,
            turn,
            depth,
            events,
            board: Mutex::new(ResearchBoard::planning(research_board_title(&question))),
            activity_id: format!("{}-research", turn.run_id),
            question,
        };
        if !run
            .send(AgUiEvent::RunStarted {
                run_id: turn.run_id.clone(),
            })
            .await
            || !run.snapshot().await
        {
            return;
        }

        let plan_text = match run
            .collect_text(
                "plan",
                PLAN_INSTRUCTION,
                &format!(
                    "Create a research plan for this question. Output only the bullet list.\n\n{}",
                    run.question
                ),
                false,
            )
            .await
        {
            Some(Ok(text)) => text,
            Some(Err(message)) => {
                run.fail(&message).await;
                return;
            }
            None => return,
        };

        let mut plan = capped_plan(parse_research_plan(&plan_text));
        // A planner can return only a writing task. Always gather evidence
        // before attempting that task, keeping its original goal id intact.
        if plan
            .iter()
            .all(|goal| goal.kind == ResearchGoalKind::Deliverable)
        {
            plan.insert(
                0,
                ParsedResearchGoal {
                    index: plan.len(),
                    kind: ResearchGoalKind::Research,
                    text: run.question.trim().to_owned(),
                },
            );
        }
        let goals: Vec<_> = plan
            .into_iter()
            .map(ParsedResearchGoal::into_goal)
            .collect();

        {
            let mut board = run
                .board
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            board.with_plan(goals.clone());
        }
        if !run.snapshot().await {
            return;
        }

        let research_goals: Vec<_> = goals
            .iter()
            .filter(|g| g.kind == ResearchGoalKind::Research)
            .cloned()
            .collect();
        let deliverable_goals: Vec<_> = goals
            .iter()
            .filter(|g| g.kind == ResearchGoalKind::Deliverable)
            .cloned()
            .collect();

        let Some((findings, mut failed, first_error)) =
            run.research_parallel(&research_goals).await
        else {
            return;
        };
        // Nothing was found, so a document would be empty or written from the
        // model's memory and still presented as research. Show the real reason.
        if !research_goals.is_empty() && findings.is_empty() {
            let reason = first_error.unwrap_or_else(|| "no helper returned findings".to_owned());
            run.fail(&format!(
                "The research could not be done, so no document was saved: {reason}"
            ))
            .await;
            return;
        }

        let mut deliverables = Vec::new();
        for goal in &deliverable_goals {
            run.set_goal(&goal.id, ResearchGoalState::Working);
            if !run.snapshot().await {
                return;
            }
            let research_blob = findings_blob(&findings);
            let prompt = format!(
                "Using the research findings below, complete this deliverable:\n{}\n\nFindings:\n{research_blob}",
                goal.text
            );
            match run
                .collect_text(&goal.id, DELIVERABLE_INSTRUCTION, &prompt, false)
                .await
            {
                Some(Ok(text)) => {
                    run.board
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .set_note(&goal.id, finding_note(&text));
                    deliverables.push(text);
                    run.set_goal(&goal.id, ResearchGoalState::Done);
                }
                Some(Err(_)) => {
                    failed.push(goal.text.clone());
                    run.set_goal(&goal.id, ResearchGoalState::Failed);
                }
                None => return,
            }
            if !run.snapshot().await {
                return;
            }
        }

        {
            let mut board = run
                .board
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            board.begin_writing();
        }
        if !run.snapshot().await {
            return;
        }

        let findings_blob = findings_blob(&findings);
        let compose_prompt = format!(
            "Write a clear, cited research document answering:\n{}\n\nUse only these findings. Prefer short sections with headings and a Sources section listing titles and URLs that appear in the findings. Do not invent sources. Keep every fact and URL from the findings; a short paragraph is not enough when the findings say more.\n\nFindings:\n{findings_blob}",
            run.question
        );
        // The write-up still runs so a long document reports progress. What is
        // saved is assembled from the findings, so a thin reply cannot replace them.
        let model_draft = match run
            .collect_text("compose", COMPOSE_INSTRUCTION, &compose_prompt, false)
            .await
        {
            Some(Ok(text)) => text,
            Some(Err(_)) => String::new(),
            None => return,
        };
        let document = assemble_research_document(ResearchReportInput {
            question: &run.question,
            depth: run.depth,
            findings: &findings,
            deliverables: &deliverables,
            failed_goals: &failed,
            model_draft: &model_draft,
        });

        let title = document_title(&run.question);
        let artifact_id = match run.save_document(&title, &document).await {
            Some(Ok(id)) => id,
            Some(Err(message)) => {
                // Still show the document inline if saving failed.
                if !run
                    .send_closing(
                        &format!("I finished the research but could not save the document: {message}\n\n{document}"),
                        None,
                    )
                    .await
                {
                    return;
                }
                run.finish_ok().await;
                return;
            }
            None => return,
        };

        if !run
            .send_closing(&research_closing(&document), Some((artifact_id, title)))
            .await
        {
            return;
        }
        run.finish_ok().await;
    }
}

fn findings_blob(findings: &[ResearchFinding]) -> String {
    findings
        .iter()
        .map(|finding| format!("## {}\n\n{}", finding.goal, finding.text))
        .collect::<Vec<_>>()
        .join("\n\n---\n\n")
}

/// Asks once, with three choices, and does not search or save.
async fn ask_for_depth(
    turn: &DeepResearchTurn,
    events: &Sender<Event>,
    ask: &sovra_core::ResearchDepthAsk,
) {
    let chips = ask
        .choices
        .iter()
        .map(|choice| ClarifyChip {
            label: choice.label.clone(),
            prompt: choice.prompt.clone(),
        })
        .collect();
    if events
        .send(Event::AgUiSurface {
            session_id: turn.session_id.clone(),
            widget: AgUiWidget::ClarifyChips {
                question: ask.question.clone(),
                chips,
            },
        })
        .await
        .is_err()
    {
        return;
    }
    let _ = events
        .send(Event::AgUi {
            session_id: turn.session_id.clone(),
            event: AgUiEvent::RunFinished {
                run_id: turn.run_id.clone(),
            },
        })
        .await;
}

/// How often a writing helper reports its word count to the chat.
const WRITING_REPORT_INTERVAL: std::time::Duration = std::time::Duration::from_secs(2);

const PLAN_INSTRUCTION: &str = "\
You are a research planner. Create a research plan, not a summary.

RULES:
- Output a bulleted list of 3 to 5 action-oriented research goals.
- Each goal starts with a verb: Investigate, Compare, Analyse, Check, etc.
- Prefix each with [RESEARCH] or [DELIVERABLE].
- [RESEARCH]: information gathering.
- [DELIVERABLE]: synthesis written after research (at most one).
- Do not research the content yourself — only list the goals.
";

fn research_instruction(depth: ResearchDepth) -> &'static str {
    match depth {
        ResearchDepth::Short => {
            "\
You are one research helper on a team. Answer only the assigned research goal.
Use web_search when you need current facts. Cite only titles and URLs the tools return.
Write a short overview with a few bullets and a short Sources list. Do not invent sources.
"
        }
        ResearchDepth::Detailed => {
            "\
You are one research helper on a team. Answer only the assigned research goal.
Use web_search when you need current facts. Cite only titles and URLs the tools return.
Write the facts, numbers and names the sources give, with a Sources list of those titles and URLs.
Do not stop at one sentence when the sources say more. Do not invent sources.
"
        }
        ResearchDepth::VeryDetailed => {
            "\
You are one research helper on a team. Answer only the assigned research goal.
Use web_search when you need current facts. Cite only titles and URLs the tools return.
Write the facts, numbers and names the sources give, with a Sources list of those titles and URLs.
Also say what was uncertain, where sources disagreed, and what you could not find.
Do not invent sources.
"
        }
    }
}

const DELIVERABLE_INSTRUCTION: &str = "\
You synthesise research findings into the requested deliverable.
Use only the findings provided. Keep citations that already appear there.
";

const COMPOSE_INSTRUCTION: &str = "\
You write the final research document for a non-technical reader.
Use Markdown with clear headings. Include a Sources section.
Use only the findings provided; never invent titles or URLs.
";

impl ResearchRun<'_> {
    async fn send(&self, event: AgUiEvent) -> bool {
        self.events
            .send(Event::AgUi {
                session_id: self.turn.session_id.clone(),
                event,
            })
            .await
            .is_ok()
    }

    async fn snapshot(&self) -> bool {
        let board = self
            .board
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        self.send(AgUiEvent::ActivitySnapshot {
            message_id: self.activity_id.clone(),
            activity: LiveActivity::Research(board),
        })
        .await
    }

    fn set_goal(&self, goal_id: &str, state: ResearchGoalState) {
        self.board
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .set(goal_id, state);
    }

    async fn fail(&self, message: &str) {
        {
            let mut board = self
                .board
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            board.finish("Research could not finish");
        }
        let _ = self.snapshot().await;
        let _ = self
            .send(AgUiEvent::RunError {
                message: message.into(),
            })
            .await;
    }

    async fn finish_ok(&self) {
        {
            let mut board = self
                .board
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            board.finish("Your research report is saved");
        }
        if self.snapshot().await {
            let _ = self
                .send(AgUiEvent::RunFinished {
                    run_id: self.turn.run_id.clone(),
                })
                .await;
        }
    }

    /// Runs research goals concurrently; updates the board as each finishes.
    /// Returns `None` if the UI disconnected.
    /// Also returns the first goal's error, for a run where every goal failed.
    async fn research_parallel(
        &self,
        goals: &[sovra_core::ResearchGoal],
    ) -> Option<(Vec<ResearchFinding>, Vec<String>, Option<String>)> {
        if goals.is_empty() {
            return Some((Vec::new(), Vec::new(), None));
        }
        for goal in goals {
            self.set_goal(&goal.id, ResearchGoalState::Working);
        }
        if !self.snapshot().await {
            return None;
        }

        // Built as owned, boxed futures before they are polled: a lazy `map` over
        // borrowed goals inside `buffered` is not `Send` for every lifetime, which
        // the runtime needs to spawn this run.
        let mut tasks: Vec<futures::future::BoxFuture<'_, _>> = Vec::with_capacity(goals.len());
        let instruction = research_instruction(self.depth);
        for (index, goal) in goals.iter().enumerate() {
            let goal_id = goal.id.clone();
            let goal_text = goal.text.clone();
            let prompt = format!(
                "Research goal:\n{goal_text}\n\nOverall question:\n{}",
                self.question
            );
            tasks.push(Box::pin(async move {
                let result = self
                    .collect_text(&goal_id, instruction, &prompt, true)
                    .await;
                (index, goal_id, goal_text, result)
            }));
        }

        // A slow first goal must not hide completed work or starve the
        // quiet deadline. Restore plan order only when assembling the report.
        let mut results = futures::stream::iter(tasks).buffer_unordered(MAX_PARALLEL_GOALS);
        let mut findings = Vec::new();
        let mut failed = Vec::new();
        let mut first_error = None;
        while let Some((index, goal_id, goal_text, result)) = results.next().await {
            match result {
                Some(Ok(text)) if text.trim().is_empty() => {
                    first_error.get_or_insert_with(|| "a helper returned nothing".to_owned());
                    failed.push((index, goal_text));
                    self.set_goal(&goal_id, ResearchGoalState::Failed);
                }
                Some(Ok(text)) => {
                    self.board
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .set_note(&goal_id, finding_note(&text));
                    findings.push((
                        index,
                        ResearchFinding {
                            goal: goal_text,
                            text,
                        },
                    ));
                    self.set_goal(&goal_id, ResearchGoalState::Done);
                }
                Some(Err(message)) => {
                    first_error.get_or_insert(message);
                    failed.push((index, goal_text));
                    self.set_goal(&goal_id, ResearchGoalState::Failed);
                }
                None => return None,
            }
            if !self.snapshot().await {
                return None;
            }
        }
        findings.sort_by_key(|(index, _)| *index);
        failed.sort_by_key(|(index, _)| *index);
        Some((
            findings.into_iter().map(|(_, finding)| finding).collect(),
            failed.into_iter().map(|(_, goal)| goal).collect(),
            first_error,
        ))
    }

    /// Runs one isolated helper and returns its full answer text (not streamed to chat).
    async fn collect_text(
        &self,
        invocation_suffix: &str,
        instruction: &str,
        prompt: &str,
        with_search: bool,
    ) -> Option<Result<String, String>> {
        let invocation = format!("{}-{invocation_suffix}", self.turn.run_id);
        let runner = match self
            .harness
            .research_runner(instruction, &invocation, with_search)
            .await
        {
            Ok(runner) => runner,
            Err(error) => return Some(Err(self.harness.safe_error(&error))),
        };
        let harness = self.harness;
        let collected = async {
            let mut stream = runner
                .run_str(
                    DEFAULT_USER_ID,
                    &invocation,
                    Content::new("user").with_text(prompt),
                )
                .await
                .map_err(|error| harness.safe_error(&error))?;
            let mut deltas = EventTextDeltas::default();
            let mut text = String::new();
            // A long write-up is otherwise silent until it ends; reporting its
            // progress keeps the chat from treating it as a stalled model.
            let mut reported = std::time::Instant::now();
            while let Some(item) = stream.next().await {
                let event = item.map_err(|error| harness.safe_error(&error))?;
                let delta_event = deltas.push(&event);
                if let (_, Some(chunk)) = extract_output(&delta_event) {
                    text.push_str(&chunk);
                    if reported.elapsed() >= WRITING_REPORT_INTERVAL {
                        reported = std::time::Instant::now();
                        self.board
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .report_writing(
                                Some(invocation_suffix),
                                text.split_whitespace().count(),
                            );
                        if !self.snapshot().await {
                            return Err("The chat closed while research was writing.".to_owned());
                        }
                    }
                }
            }
            Ok(text)
        }
        .await;
        Some(collected)
    }

    async fn save_document(&self, title: &str, content: &str) -> Option<Result<String, String>> {
        let Some(saver) = &self.harness.artifact_saver else {
            return Some(Err(
                "Saving documents is unavailable in this session.".into()
            ));
        };
        let draft = ArtifactDraft {
            title: title.to_owned(),
            kind: ArtifactKind::Document,
            language: String::new(),
            content: content.to_owned(),
            source: ArtifactSource {
                session_id: self.turn.session_id.clone(),
                message_id: self.activity_id.clone(),
                author: "Research".into(),
                shared_from: String::new(),
            },
        };
        match saver.save(draft).await {
            Ok(artifact) => Some(Ok(artifact.id)),
            Err(message) => Some(Err(message)),
        }
    }

    async fn send_closing(&self, text: &str, artifact: Option<(String, String)>) -> bool {
        let message_id = format!("{}-closing", self.turn.run_id);
        if !self
            .send(AgUiEvent::TextMessageStart {
                message_id: message_id.clone(),
                subagent_run_id: None,
            })
            .await
        {
            return false;
        }
        if !self
            .send(AgUiEvent::TextMessageContent {
                message_id: message_id.clone(),
                delta: text.into(),
            })
            .await
        {
            return false;
        }
        if !self
            .send(AgUiEvent::TextMessageEnd {
                message_id: message_id.clone(),
            })
            .await
        {
            return false;
        }
        if let Some((artifact_id, title)) = artifact
            && self
                .events
                .send(Event::AgUiSurface {
                    session_id: self.turn.session_id.clone(),
                    widget: AgUiWidget::ArtifactSaved {
                        artifact_id,
                        title,
                        artifact_kind: ArtifactKind::Document,
                    },
                })
                .await
                .is_err()
        {
            return false;
        }
        true
    }
}

impl AdkHarness {
    async fn research_runner(
        &self,
        instruction: &str,
        invocation: &str,
        with_search: bool,
    ) -> Result<Runner, crate::Error> {
        let mut builder = crate::work_log::harden(
            LlmAgentBuilder::new("DeepResearchHelper")
                .description("Researches one goal on the deep-research board.")
                .instruction(instruction)
                .global_instruction(&self.standing_instruction)
                .model(Arc::clone(&self.llm)),
            sovra_core::work::HELPER_MAX_STEPS,
        );
        for tool in self.research_tools(with_search) {
            builder = builder.tool(tool);
        }
        let agent = builder.build().map_err(crate::Error::AgentBuild)?;
        let sessions = Arc::new(InMemorySessionService::new());
        sessions
            .create(CreateRequest {
                app_name: self.app_name.clone(),
                user_id: DEFAULT_USER_ID.to_owned(),
                session_id: Some(invocation.to_owned()),
                state: HashMap::new(),
            })
            .await
            .map_err(crate::Error::Session)?;
        Runner::builder()
            .app_name(&self.app_name)
            .agent(Arc::new(agent))
            .session_service(sessions as Arc<dyn SessionService>)
            .run_config(crate::run_config())
            .build()
            .map_err(crate::Error::RunnerBuild)
    }
}

impl AdkHarness {
    /// The web tools a research helper works with. They come from the search
    /// client: the harness's stored tools never hold them, because the chat
    /// keeps web search on its own specialist.
    fn research_tools(&self, with_search: bool) -> Vec<Arc<dyn adk_core::Tool>> {
        match &self.search {
            Some(client) if with_search && self.web_search_enabled => {
                crate::web_search::agent_tools(client)
            }
            _ => Vec::new(),
        }
    }
}

/// Most research goals one run starts; the planner is asked for three to five.
const MAX_RESEARCH_GOALS: usize = 6;
/// Most write-ups after the research; the planner is asked for at most one.
const MAX_DELIVERABLE_GOALS: usize = 1;
/// Most research helpers working at once, so a long plan does not flood the AI service.
const MAX_PARALLEL_GOALS: usize = 4;

/// Keeps a plan to the size the planner was asked for, whatever it wrote. The
/// board and the run both use the result, so they always agree.
fn capped_plan(parsed: Vec<ParsedResearchGoal>) -> Vec<ParsedResearchGoal> {
    let (mut research, mut deliverables) = (0_usize, 0_usize);
    parsed
        .into_iter()
        .filter(|goal| {
            let (count, limit) = match goal.kind {
                ResearchGoalKind::Research => (&mut research, MAX_RESEARCH_GOALS),
                ResearchGoalKind::Deliverable => (&mut deliverables, MAX_DELIVERABLE_GOALS),
            };
            *count += 1;
            *count <= limit
        })
        .collect()
}

fn document_title(prompt: &str) -> String {
    let words: Vec<&str> = prompt.split_whitespace().take(8).collect();
    if words.is_empty() {
        "Research report".into()
    } else {
        let mut title = words.join(" ");
        if prompt.split_whitespace().count() > 8 {
            title.push('…');
        }
        title
    }
}

/// Unique-ish run id for tests and one-shot launches.
pub fn new_research_run_id() -> String {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    format!("research-{millis}")
}

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use adk_core::{Content, Llm, LlmRequest, LlmResponse, LlmResponseStream, Part};
    use sovra_core::artifacts::Artifact;
    use sovra_core::{
        AgUiEvent, AgUiWidget, AgentConfig, Event, LiveActivity, ResearchBoard, ResearchGoalState,
        Timestamp,
    };

    use super::{DeepResearchTurn, new_research_run_id};
    use crate::AdkHarness;
    use crate::artifacts::ArtifactSaver;
    use crate::web_search::SearchClient;

    /// Scripted model: plan → per-goal findings → compose. Records overlap.
    struct ResearchLlm {
        active: Arc<AtomicUsize>,
        max_active: Arc<AtomicUsize>,
        goal_calls: Arc<AtomicUsize>,
        /// How the final write-up comes back.
        compose: Compose,
        /// Replaces the scripted plan when set.
        plan: Option<String>,
        /// Every research goal ends in a model error.
        fail_goals: bool,
        /// Tool names offered with each research goal's first request.
        goal_tools: Arc<Mutex<Vec<Vec<String>>>>,
    }

    /// How the scripted model writes the final document.
    #[derive(Clone, Copy, Default, PartialEq, Eq)]
    enum Compose {
        /// The whole document at once.
        #[default]
        Full,
        /// The document in pieces spread over a few seconds.
        Slow,
        /// One short paragraph with none of the findings.
        Thin,
    }

    /// What one scripted research run is set up with.
    #[derive(Default)]
    struct Script {
        compose: Compose,
        plan: Option<String>,
        fail_goals: bool,
        prompt: Option<String>,
        unattended: bool,
    }

    /// What a scripted run produced and recorded.
    struct Outcome {
        events: Vec<Event>,
        max_active: usize,
        goal_calls: usize,
        searches: usize,
        saved: usize,
        goal_tools: Vec<Vec<String>>,
        saved_bodies: Vec<String>,
    }

    #[async_trait::async_trait]
    impl Llm for ResearchLlm {
        fn name(&self) -> &'static str {
            "deep-research-test"
        }

        async fn generate_content(
            &self,
            request: LlmRequest,
            _stream: bool,
        ) -> adk_core::Result<LlmResponseStream> {
            let seen = format!("{request:?}");
            let text = if seen.contains("Create a research plan") {
                self.plan.clone().unwrap_or_else(|| {
                    "- [RESEARCH] Investigate heat pump efficiency ratings\n\
                 - [RESEARCH] Compare running costs versus gas boilers\n\
                 - [DELIVERABLE] Write a homeowner summary table\n"
                        .to_owned()
                })
            } else if seen.contains("Write a clear, cited research document")
                || seen.contains("final research document")
            {
                if self.compose == Compose::Slow {
                    let pieces = [
                        "# Heat pumps vs gas boilers\n\n",
                        "Heat pumps win on running cost ",
                        "in most climates.\n\n## Sources\n\n",
                        "- Example Source — https://example.test/heat-pumps\n",
                    ];
                    let stream = futures::StreamExt::then(
                        futures::stream::iter(pieces),
                        |piece| async move {
                            tokio::time::sleep(Duration::from_millis(900)).await;
                            Ok(LlmResponse {
                                content: Some(Content::new("model").with_text(piece)),
                                partial: true,
                                ..LlmResponse::default()
                            })
                        },
                    );
                    return Ok(Box::pin(stream));
                }
                if self.compose == Compose::Thin {
                    "Too short.".to_owned()
                } else {
                    "# Heat pumps vs gas boilers\n\nHeat pumps win on running cost in most climates.\n\n## Sources\n\n- Example Source — https://example.test/heat-pumps\n".to_owned()
                }
            } else if seen.contains("complete this deliverable") {
                "| Option | Running cost |\n| --- | --- |\n| Heat pump | Lower |\n| Gas boiler | Higher |\n".to_owned()
            } else if self.fail_goals {
                return Err(adk_core::AdkError::model("the AI service refused the key"));
            } else if !seen.contains("FunctionResponse") {
                // A goal's first step: search the web, as the instruction asks.
                self.goal_tools
                    .lock()
                    .expect("goal tools")
                    .push(request.tools.keys().cloned().collect());
                let call = LlmResponse {
                    content: Some(Content {
                        role: "model".into(),
                        parts: vec![Part::FunctionCall {
                            name: "web_search".into(),
                            args: serde_json::json!({ "queries": ["heat pump efficiency"] }),
                            id: Some("search-1".into()),
                            thought_signature: None,
                        }],
                    }),
                    ..LlmResponse::default()
                };
                return Ok(Box::pin(futures::stream::iter(vec![Ok(call)])));
            } else {
                let current = self.active.fetch_add(1, Ordering::SeqCst) + 1;
                self.max_active.fetch_max(current, Ordering::SeqCst);
                self.goal_calls.fetch_add(1, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(40)).await;
                self.active.fetch_sub(1, Ordering::SeqCst);
                // Every goal's tool call asks about efficiency, so the goal
                // line is what picks the scripted finding.
                if seen.contains("running cost") {
                    "A heat pump costs about 40 percent less to run than a gas boiler.\n\nSources:\n- Home Energy — https://example.test/running-cost\n"
                } else {
                    "Cold-climate heat pumps keep a COP of 2.4 at -7C. It is uncertain whether subsidies cover installation.\n\nSources:\n- Efficiency Lab — https://example.test/cop-cold\n"
                }
                .to_owned()
            };
            let responses = vec![Ok(LlmResponse {
                content: Some(Content::new("model").with_text(text)),
                partial: true,
                ..LlmResponse::default()
            })];
            Ok(Box::pin(futures::stream::iter(responses)))
        }
    }

    async fn run_research(script: Script) -> Outcome {
        let active = Arc::new(AtomicUsize::new(0));
        let max_active = Arc::new(AtomicUsize::new(0));
        let goal_calls = Arc::new(AtomicUsize::new(0));
        let goal_tools = Arc::new(Mutex::new(Vec::new()));
        let llm = Arc::new(ResearchLlm {
            active: Arc::clone(&active),
            max_active: Arc::clone(&max_active),
            goal_calls: Arc::clone(&goal_calls),
            compose: script.compose,
            plan: script.plan,
            fail_goals: script.fail_goals,
            goal_tools: Arc::clone(&goal_tools),
        });
        let base =
            AdkHarness::with_llm_and_tools(&AgentConfig::default(), llm, vec![]).expect("harness");
        let searches = Arc::new(AtomicUsize::new(0));
        let search_count = Arc::clone(&searches);
        let search = SearchClient::from_fn(move |_query| {
            search_count.fetch_add(1, Ordering::SeqCst);
            async {
            Ok(r#"{"results":[{"title":"Example Source","url":"https://example.test/heat-pumps","snippet":"Efficient.","sources":["test"]}]}"#.into())
            }
        })
        .with_page_reader(|url| async move {
            Ok(sovra_core::WebPage {
                url,
                title: "Page".to_owned(),
                text: "page text".to_owned(),
                truncated: false,
            })
        });
        let harness = base.with_web_search(search).expect("search");
        let saved = Arc::new(AtomicUsize::new(0));
        let saved_count = Arc::clone(&saved);
        let saved_bodies = Arc::new(Mutex::new(Vec::new()));
        let saved_body_log = Arc::clone(&saved_bodies);
        let harness = harness
            .with_artifact_saver(ArtifactSaver::from_fn(move |draft| {
                let saved_count = Arc::clone(&saved_count);
                let saved_body_log = Arc::clone(&saved_body_log);
                async move {
                    saved_count.fetch_add(1, Ordering::SeqCst);
                    saved_body_log
                        .lock()
                        .expect("saved bodies")
                        .push(draft.content.clone());
                    Ok(Artifact::from_draft("doc-1".into(), draft, Timestamp(1)))
                }
            }))
            .expect("saver");
        let (tx, rx) = async_channel::unbounded();
        let turn = DeepResearchTurn {
            session_id: "chat".into(),
            run_id: new_research_run_id(),
            prompt: script.prompt.unwrap_or_else(|| {
                "Compare heat pumps vs gas boilers for a small family home\n\nWrite a detailed report."
                    .into()
            }),
            unattended: script.unattended,
        };
        harness.run_deep_research(&turn, &tx).await;
        drop(tx);
        let mut out = Vec::new();
        while let Ok(event) = rx.recv().await {
            out.push(event);
        }
        Outcome {
            events: out,
            max_active: max_active.load(Ordering::SeqCst),
            goal_calls: goal_calls.load(Ordering::SeqCst),
            searches: searches.load(Ordering::SeqCst),
            saved: saved.load(Ordering::SeqCst),
            goal_tools: goal_tools.lock().expect("goal tools").clone(),
            saved_bodies: saved_bodies.lock().expect("saved bodies").clone(),
        }
    }

    #[tokio::test]
    async fn finished_report_survives_the_chat_and_phone_history_path() {
        let outcome = run_research(Script::default()).await;
        let mut workspace = sovra_core::WorkspaceState::new(0);
        workspace.session_id = "chat".into();
        workspace.submit_prompt("/deep-research Compare heat pumps");
        for event in &outcome.events {
            workspace.apply_event(event);
        }
        assert!(!workspace.is_generating);
        let thread = workspace.active_thread().expect("recorded chat");
        let report = &outcome.saved_bodies[0];
        let closing = thread.messages.last().expect("report");
        assert!(closing.text.contains(report));
        assert!(
            closing
                .widgets
                .iter()
                .any(|widget| matches!(widget, AgUiWidget::ArtifactSaved { .. }))
        );
        let page = sovra_core::remote_control::data::messages(thread, None, Some(1), &[]);
        assert_eq!(page["messages"][0]["text"], closing.text);
    }

    #[tokio::test]
    async fn deliverable_only_plan_still_researches_the_question() {
        let outcome = run_research(Script {
            plan: Some("- [DELIVERABLE] Write a homeowner summary table".into()),
            ..Script::default()
        })
        .await;
        assert!(outcome.searches > 0);
        assert_eq!(outcome.saved, 1);
    }

    /// Regression: research helpers were given no tools at all, because the
    /// harness never stores the web tools the runner looked for. They answered
    /// from memory while the person was told the web had been searched.
    #[tokio::test]
    async fn research_helpers_are_given_the_web_tools_and_use_them() {
        let outcome = run_research(Script::default()).await;
        assert_eq!(outcome.goal_tools.len(), 2, "{:?}", outcome.goal_tools);
        for tools in &outcome.goal_tools {
            assert!(tools.iter().any(|name| name == "web_search"), "{tools:?}");
            assert!(
                tools.iter().any(|name| name == "read_web_page"),
                "{tools:?}"
            );
        }
        assert!(
            outcome.searches >= 2,
            "each research goal must reach the search client: {}",
            outcome.searches
        );
    }

    #[test]
    fn a_research_runner_built_with_search_has_both_web_tools() {
        let llm = Arc::new(ResearchLlm {
            active: Arc::default(),
            max_active: Arc::default(),
            goal_calls: Arc::default(),
            compose: Compose::Full,
            plan: None,
            fail_goals: false,
            goal_tools: Arc::default(),
        });
        let base =
            AdkHarness::with_llm_and_tools(&AgentConfig::default(), llm, vec![]).expect("harness");
        assert!(base.research_tools(true).is_empty(), "no search client");
        let search = SearchClient::from_fn(|_query| async { Ok("{}".to_owned()) })
            .with_page_reader(|url| async move {
                Ok(sovra_core::WebPage {
                    url,
                    title: "Page".to_owned(),
                    text: "page text".to_owned(),
                    truncated: false,
                })
            });
        let harness = base.with_web_search(search).expect("search");
        let names: Vec<String> = harness
            .research_tools(true)
            .iter()
            .map(|tool| tool.name().to_owned())
            .collect();
        assert_eq!(names, ["web_search", "read_web_page"]);
        assert!(harness.research_tools(false).is_empty());
    }

    /// Regression: a planner that wrote an essay started one helper per line,
    /// all at once.
    #[tokio::test]
    async fn a_long_plan_is_capped_and_runs_a_few_goals_at_a_time() {
        let plan = (0..40).fold(String::new(), |mut plan, line| {
            let _ = writeln!(plan, "- Investigate question number {line} in depth");
            plan
        });
        let outcome = run_research(Script {
            plan: Some(plan),
            ..Script::default()
        })
        .await;
        assert_eq!(outcome.goal_tools.len(), super::MAX_RESEARCH_GOALS);
        assert!(
            outcome.max_active <= super::MAX_PARALLEL_GOALS,
            "{}",
            outcome.max_active
        );
        let board = last_board(&outcome.events);
        assert_eq!(board.goals.len(), super::MAX_RESEARCH_GOALS, "{board:?}");
        assert_eq!(outcome.saved, 1);
    }

    #[test]
    fn a_plan_keeps_one_deliverable_and_six_research_goals() {
        let plan = (0..9).fold(String::new(), |mut plan, line| {
            let _ = writeln!(
                plan,
                "- [RESEARCH] Investigate topic {line}\n- [DELIVERABLE] Write table {line}"
            );
            plan
        });
        let kept = super::capped_plan(sovra_core::parse_research_plan(&plan));
        let research = kept
            .iter()
            .filter(|goal| goal.kind == sovra_core::ResearchGoalKind::Research)
            .count();
        assert_eq!(research, super::MAX_RESEARCH_GOALS);
        assert_eq!(kept.len() - research, super::MAX_DELIVERABLE_GOALS);
    }

    /// Regression: with every goal failed, an empty document was still saved
    /// and announced as ready, and the real error was never shown.
    #[tokio::test]
    async fn research_where_every_goal_failed_reports_the_error_and_saves_nothing() {
        let outcome = run_research(Script {
            fail_goals: true,
            ..Script::default()
        })
        .await;
        assert_eq!(outcome.saved, 0, "nothing must be saved");
        assert!(
            !outcome
                .events
                .iter()
                .any(|event| matches!(event, Event::AgUiSurface { .. })),
            "{:?}",
            outcome.events
        );
        let error = outcome.events.iter().find_map(|event| match event {
            Event::AgUi {
                event: AgUiEvent::RunError { message },
                ..
            } => Some(message.clone()),
            _ => None,
        });
        assert!(
            error
                .as_deref()
                .is_some_and(|message| message.contains("refused the key")),
            "{error:?}"
        );
    }

    fn last_board(events: &[Event]) -> ResearchBoard {
        events
            .iter()
            .rev()
            .find_map(|event| match event {
                Event::AgUi {
                    event:
                        AgUiEvent::ActivitySnapshot {
                            activity: LiveActivity::Research(board),
                            ..
                        },
                    ..
                } => Some(board.clone()),
                _ => None,
            })
            .expect("a board snapshot")
    }

    #[tokio::test]
    async fn parallel_goals_overlap_emit_board_and_save_document() {
        let Outcome {
            events,
            max_active,
            goal_calls,
            saved,
            ..
        } = run_research(Script::default()).await;
        assert_eq!(saved, 1, "document must be saved");
        assert!(
            max_active >= 2,
            "independent research goals must overlap in time"
        );
        assert!(goal_calls >= 2, "each research goal must run");

        let agui: Vec<&AgUiEvent> = events
            .iter()
            .filter_map(|event| match event {
                Event::AgUi { event, .. } => Some(event),
                _ => None,
            })
            .collect();
        assert!(
            matches!(agui.first(), Some(AgUiEvent::RunStarted { .. })),
            "{agui:?}"
        );
        assert!(
            matches!(agui.last(), Some(AgUiEvent::RunFinished { .. })),
            "{agui:?}"
        );

        let boards: Vec<ResearchBoard> = agui
            .iter()
            .filter_map(|event| match event {
                AgUiEvent::ActivitySnapshot {
                    activity: LiveActivity::Research(board),
                    ..
                } => Some(board.clone()),
                _ => None,
            })
            .collect();
        assert!(
            boards
                .iter()
                .any(|board| board.working_count() >= 2 || board.lanes().working.len() >= 2),
            "board must expose concurrent working lanes: {boards:?}"
        );
        assert!(
            boards.last().is_some_and(|board| {
                board.finished
                    && board
                        .goals
                        .iter()
                        .filter(|goal| {
                            matches!(
                                goal.state,
                                ResearchGoalState::Done | ResearchGoalState::Failed
                            )
                        })
                        .count()
                        >= 2
            }),
            "final board must finish with done goals: {boards:?}"
        );

        assert!(
            events.iter().any(|event| matches!(
                event,
                Event::AgUiSurface {
                    widget: AgUiWidget::ArtifactSaved {
                        artifact_kind: sovra_core::artifacts::ArtifactKind::Document,
                        ..
                    },
                    ..
                }
            )),
            "run must emit a Document artifact card: {events:?}"
        );

        let text_messages: Vec<&str> = agui
            .iter()
            .filter_map(|event| match event {
                AgUiEvent::TextMessageContent { delta, .. } => Some(delta.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            text_messages.len(),
            1,
            "only the closing note should appear in chat text: {text_messages:?}"
        );
        assert!(
            text_messages[0].contains("COP of 2.4"),
            "the closing must include report substance: {}",
            text_messages[0]
        );
        assert!(
            text_messages[0].contains("A copy is saved in Artifacts."),
            "{text_messages:?}"
        );
        let board = last_board(&events);
        assert!(
            board
                .goals
                .iter()
                .any(|goal| goal.note.contains("COP of 2.4")),
            "a finished goal shows what was found: {board:?}"
        );
    }

    /// Regression: a long write-up sent nothing until it ended, so the chat's
    /// stall timer stopped deep research mid-document. It now reports progress.
    #[tokio::test]
    async fn a_slow_write_up_reports_its_progress_while_writing() {
        let events = run_research(Script {
            compose: Compose::Slow,
            ..Script::default()
        })
        .await
        .events;
        let statuses: Vec<String> = events
            .iter()
            .filter_map(|event| match event {
                Event::AgUi {
                    event:
                        AgUiEvent::ActivitySnapshot {
                            activity: LiveActivity::Research(board),
                            ..
                        },
                    ..
                } => Some(board.status.clone()),
                _ => None,
            })
            .collect();
        assert!(
            statuses.iter().any(
                |status| status.starts_with("Writing your research document…")
                    && status.ends_with("so far")
            ),
            "{statuses:?}"
        );
    }

    fn clarify(events: &[Event]) -> Option<(String, Vec<sovra_core::ClarifyChip>)> {
        events.iter().find_map(|event| match event {
            Event::AgUiSurface {
                widget: AgUiWidget::ClarifyChips { question, chips },
                ..
            } => Some((question.clone(), chips.clone())),
            _ => None,
        })
    }

    fn closing_text(events: &[Event]) -> String {
        events
            .iter()
            .filter_map(|event| match event {
                Event::AgUi {
                    event: AgUiEvent::TextMessageContent { delta, .. },
                    ..
                } => Some(delta.as_str()),
                _ => None,
            })
            .collect()
    }

    /// An interactive question with no length asks once, searches nothing, and
    /// the recommended choice then runs that same question and keeps the findings.
    #[tokio::test]
    async fn an_unspecified_question_asks_then_the_choice_keeps_what_was_found() {
        let question = "Compare heat pumps vs gas boilers for a small family home";
        let asked = run_research(Script {
            prompt: Some(question.into()),
            ..Script::default()
        })
        .await;
        assert_eq!(asked.searches, 0, "asking must not search");
        assert_eq!(asked.saved, 0, "asking must not save");
        assert_eq!(asked.goal_calls, 0, "asking must not start a goal");
        assert!(asked.goal_tools.is_empty(), "{:?}", asked.goal_tools);
        let (prompt, chips) = clarify(&asked.events).expect("one plain question");
        assert_eq!(prompt, "How long should this research be?");
        assert_eq!(chips.len(), 3);
        assert!(chips[1].label.contains("Recommended"), "{chips:?}");
        assert!(chips.iter().all(|chip| chip.prompt.contains(question)));
        let chat = closing_text(&asked.events);
        assert!(
            !chat.to_ascii_lowercase().contains("document is ready"),
            "{chat}"
        );
        assert!(
            !asked.events.iter().any(|event| {
                matches!(
                    event,
                    Event::AgUiSurface {
                        widget: AgUiWidget::ArtifactSaved { .. },
                        ..
                    }
                )
            }),
            "no document card before a choice"
        );

        let arguments = chips[1]
            .prompt
            .trim()
            .strip_prefix("/deep-research")
            .expect("choice continues the skill")
            .trim()
            .to_owned();
        let done = run_research(Script {
            prompt: Some(arguments),
            ..Script::default()
        })
        .await;
        assert!(
            done.max_active >= 2,
            "independent goals still overlap: {}",
            done.max_active
        );
        assert!(done.searches >= 2, "the choice searches: {}", done.searches);
        assert_eq!(done.saved, 1, "exactly one document");
        assert!(clarify(&done.events).is_none(), "must not ask again");
        let body = &done.saved_bodies[0];
        assert!(body.contains("COP of 2.4"), "{body}");
        assert!(body.contains("https://example.test/cop-cold"), "{body}");
        assert!(body.contains("40 percent"), "{body}");
        assert!(body.contains("https://example.test/running-cost"), "{body}");
        let closing = closing_text(&done.events);
        assert!(closing.contains("COP of 2.4"), "{closing}");
        assert!(
            closing.contains("A copy is saved in Artifacts."),
            "{closing}"
        );
    }

    #[tokio::test]
    async fn an_explicit_depth_and_an_unattended_run_skip_the_question() {
        let explicit = run_research(Script {
            prompt: Some("Compare heat pumps in depth for a small home".into()),
            ..Script::default()
        })
        .await;
        assert!(clarify(&explicit.events).is_none(), "{:?}", explicit.events);
        assert!(explicit.searches >= 2, "{}", explicit.searches);
        assert_eq!(explicit.saved, 1);

        let unattended = run_research(Script {
            prompt: Some("Compare heat pumps vs gas boilers for a small family home".into()),
            unattended: true,
            compose: Compose::Thin,
            ..Script::default()
        })
        .await;
        assert!(clarify(&unattended.events).is_none());
        assert_eq!(unattended.saved, 1);
        let body = &unattended.saved_bodies[0];
        assert!(body.contains("COP of 2.4"), "{body}");
        assert!(body.contains("https://example.test/running-cost"), "{body}");
        assert_ne!(body.trim(), "Too short.");
    }

    #[tokio::test]
    async fn a_thin_rewrite_is_not_what_gets_saved_and_a_short_report_invents_no_source() {
        let detailed = run_research(Script {
            compose: Compose::Thin,
            ..Script::default()
        })
        .await;
        let body = &detailed.saved_bodies[0];
        assert!(body.contains("COP of 2.4"), "{body}");
        assert!(body.contains("40 percent"), "{body}");
        assert!(body.contains("https://example.test/cop-cold"), "{body}");
        assert!(body.contains("https://example.test/running-cost"), "{body}");
        assert_ne!(body.trim(), "Too short.");

        let short = run_research(Script {
            prompt: Some("Give me a brief comparison of heat pumps and gas boilers".into()),
            ..Script::default()
        })
        .await;
        let body = &short.saved_bodies[0];
        assert!(
            !body.contains("https://example.test/heat-pumps"),
            "the write-up's extra source must not be saved: {body}"
        );
        assert!(body.contains("https://example.test/cop-cold"), "{body}");
        assert!(body.contains("https://example.test/running-cost"), "{body}");

        let very = run_research(Script {
            prompt: Some("Write a very detailed report on heat pumps versus gas boilers".into()),
            compose: Compose::Thin,
            ..Script::default()
        })
        .await;
        let body = &very.saved_bodies[0];
        assert!(body.contains("COP of 2.4"), "{body}");
        assert!(body.contains("https://example.test/running-cost"), "{body}");
        assert!(
            body.contains("What was uncertain, disagreed, or not found"),
            "{body}"
        );
        assert!(body.contains("uncertain whether subsidies"), "{body}");
        assert!(clarify(&very.events).is_none());
    }
}
