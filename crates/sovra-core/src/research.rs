//! Deep research board state and plan parsing.
//!
//! Pure helpers for the in-chat research team: parse a plan into goals, track
//! each goal's lane (waiting / working / done), and shape AG-UI snapshots so
//! the chat can show a kanban without a separate window.

use serde::{Deserialize, Serialize};

/// Skill name and specialist id that always take the parallel research path.
pub const DEEP_RESEARCH_SKILL: &str = "deep-research";
pub const DEEP_RESEARCH_AGENT_ID: &str = "DeepResearchAgent";

/// Whether this skill invocation must run as the parallel research team.
pub fn is_deep_research_skill(skill_name: &str) -> bool {
    skill_name == DEEP_RESEARCH_SKILL
}

/// Whether the tools list names the deep-research specialist.
pub fn skill_requests_deep_research(tools: &[String]) -> bool {
    tools.iter().any(|tool| tool == DEEP_RESEARCH_AGENT_ID)
}

/// Kind of goal from the research plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResearchGoalKind {
    Research,
    Deliverable,
}

/// Where a research goal sits on the board.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResearchGoalState {
    Waiting,
    Working,
    Done,
    Failed,
}

impl ResearchGoalState {
    /// Plain-words lane label shown above the column.
    pub fn lane_label(self) -> &'static str {
        match self {
            Self::Waiting => "Waiting",
            Self::Working => "Working",
            Self::Done | Self::Failed => "Done",
        }
    }
}

/// One research or deliverable goal on the board.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResearchGoal {
    pub id: String,
    pub kind: ResearchGoalKind,
    pub text: String,
    pub state: ResearchGoalState,
    /// Short note once finished (kept off the transcript; board-only).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
}

/// Phase of the overall research run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResearchPhase {
    Planning,
    Researching,
    Writing,
    Done,
}

/// Live AG-UI board for a deep-research run (`activityType: "sovra.research"`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResearchBoard {
    pub title: String,
    /// Plain-words status ("Planning your research…", "3 helpers working…").
    pub status: String,
    pub phase: ResearchPhase,
    pub goals: Vec<ResearchGoal>,
    pub finished: bool,
}

impl ResearchBoard {
    pub fn planning(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            status: "Planning your research…".to_owned(),
            phase: ResearchPhase::Planning,
            goals: Vec::new(),
            finished: false,
        }
    }

    /// Replaces goals from a parsed plan; every goal starts Waiting.
    pub fn with_plan(&mut self, goals: Vec<ResearchGoal>) {
        self.goals = goals;
        self.phase = ResearchPhase::Researching;
        let research = self
            .goals
            .iter()
            .filter(|g| g.kind == ResearchGoalKind::Research)
            .count();
        self.status = if research == 0 {
            "No research goals yet".to_owned()
        } else if research == 1 {
            "1 research goal ready…".to_owned()
        } else {
            format!("{research} research goals ready…")
        };
    }

    pub fn set(&mut self, goal_id: &str, state: ResearchGoalState) {
        if let Some(goal) = self.goals.iter_mut().find(|g| g.id == goal_id) {
            let label = goal.text.clone();
            goal.state = state;
            self.status = match state {
                ResearchGoalState::Working => {
                    let short = truncate_words(&label, 8);
                    format!("Looking into: {short}")
                }
                ResearchGoalState::Done => {
                    let done = self
                        .goals
                        .iter()
                        .filter(|g| {
                            matches!(g.state, ResearchGoalState::Done | ResearchGoalState::Failed)
                        })
                        .count();
                    let total = self.goals.len();
                    format!("{done} of {total} goals finished")
                }
                ResearchGoalState::Failed => {
                    format!("Could not finish: {}", truncate_words(&label, 8))
                }
                ResearchGoalState::Waiting => self.status.clone(),
            };
        }
    }

    pub fn set_note(&mut self, goal_id: &str, note: impl Into<String>) {
        if let Some(goal) = self.goals.iter_mut().find(|g| g.id == goal_id) {
            goal.note = note.into();
        }
    }

    /// Live progress while a helper writes: `goal_id` names the goal being written,
    /// or `None` for the final document. Showing it also tells the chat the run is
    /// still working, so a long write-up is not mistaken for a stalled model.
    pub fn report_writing(&mut self, goal_id: Option<&str>, words: usize) {
        let unit = if words == 1 { "word" } else { "words" };
        self.status = match goal_id.and_then(|id| self.goals.iter().find(|g| g.id == id)) {
            Some(goal) => format!(
                "Writing: {} · {words} {unit} so far",
                truncate_words(&goal.text, 8)
            ),
            None => format!("Writing your research document… {words} {unit} so far"),
        };
    }

    pub fn begin_writing(&mut self) {
        self.phase = ResearchPhase::Writing;
        "Writing your research document…".clone_into(&mut self.status);
    }

    pub fn finish(&mut self, status: impl Into<String>) {
        self.finished = true;
        self.phase = ResearchPhase::Done;
        self.status = status.into();
        for goal in &mut self.goals {
            if matches!(
                goal.state,
                ResearchGoalState::Waiting | ResearchGoalState::Working
            ) {
                goal.state = ResearchGoalState::Failed;
            }
        }
    }

    /// Goals grouped into waiting / working / done lanes for the kanban.
    pub fn lanes(&self) -> ResearchLanes<'_> {
        let mut waiting = Vec::new();
        let mut working = Vec::new();
        let mut done = Vec::new();
        for goal in &self.goals {
            match goal.state {
                ResearchGoalState::Waiting => waiting.push(goal),
                ResearchGoalState::Working => working.push(goal),
                ResearchGoalState::Done | ResearchGoalState::Failed => done.push(goal),
            }
        }
        ResearchLanes {
            waiting,
            working,
            done,
        }
    }

    pub fn working_count(&self) -> usize {
        self.goals
            .iter()
            .filter(|g| g.state == ResearchGoalState::Working)
            .count()
    }
}

/// Borrowed lane lists for rendering.
#[derive(Debug)]
pub struct ResearchLanes<'a> {
    pub waiting: Vec<&'a ResearchGoal>,
    pub working: Vec<&'a ResearchGoal>,
    pub done: Vec<&'a ResearchGoal>,
}

/// A goal line parsed from the plan generator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedResearchGoal {
    pub index: usize,
    pub kind: ResearchGoalKind,
    pub text: String,
}

impl ParsedResearchGoal {
    pub fn into_goal(self) -> ResearchGoal {
        ResearchGoal {
            id: format!("goal-{}", self.index),
            kind: self.kind,
            text: self.text,
            state: ResearchGoalState::Waiting,
            note: String::new(),
        }
    }
}

/// Extract typed goals from a plan (bullets with `[RESEARCH]` / `[DELIVERABLE]`).
///
/// Falls back to plain bullet/numbered lines as research goals when tags are absent.
pub fn parse_research_plan(plan_text: &str) -> Vec<ParsedResearchGoal> {
    let mut goals = Vec::new();
    for line in plan_text.lines() {
        let stripped = line.trim();
        if stripped.is_empty() {
            continue;
        }
        if let Some(goal) = parse_tagged_line(stripped) {
            goals.push(ParsedResearchGoal {
                index: goals.len(),
                kind: goal.0,
                text: goal.1,
            });
        }
    }
    if goals.is_empty() {
        for line in plan_text.lines() {
            let cleaned = strip_bullet(line.trim());
            if cleaned.chars().count() > 10 {
                goals.push(ParsedResearchGoal {
                    index: goals.len(),
                    kind: ResearchGoalKind::Research,
                    text: cleaned,
                });
            }
        }
    }
    goals
}

fn parse_tagged_line(line: &str) -> Option<(ResearchGoalKind, String)> {
    let cleaned = strip_bullet(line);
    let upper = cleaned.to_ascii_uppercase();
    let (prefix, kind) = [
        ("[RESEARCH]", ResearchGoalKind::Research),
        ("[DELIVERABLE]", ResearchGoalKind::Deliverable),
        ("RESEARCH:", ResearchGoalKind::Research),
        ("DELIVERABLE:", ResearchGoalKind::Deliverable),
    ]
    .into_iter()
    .find(|(prefix, _)| upper.starts_with(prefix))?;
    let rest = cleaned.get(prefix.len()..)?.trim();
    (rest.chars().count() > 5).then(|| (kind, rest.to_owned()))
}

fn strip_bullet(line: &str) -> String {
    let mut chars = line.chars().peekable();
    match chars.peek() {
        Some('-' | '*' | '•') => {
            chars.next();
            chars.next_if(|c| c.is_whitespace());
        }
        Some(c) if c.is_ascii_digit() => {
            while chars.peek().is_some_and(char::is_ascii_digit) {
                chars.next();
            }
            chars.next_if(|c| *c == '.' || *c == ')');
            chars.next_if(|c| c.is_whitespace());
        }
        _ => {}
    }
    chars.collect::<String>().trim().to_owned()
}

fn truncate_words(text: &str, max_words: usize) -> String {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.len() <= max_words {
        return text.to_owned();
    }
    format!("{}…", words[..max_words].join(" "))
}

/// Short title for the board from the user's research question.
pub fn research_board_title(prompt: &str) -> String {
    let trimmed = prompt.trim();
    if trimmed.is_empty() {
        return "Deep research".to_owned();
    }
    let words: Vec<&str> = trimmed.split_whitespace().collect();
    if words.len() <= 10 {
        trimmed.to_owned()
    } else {
        format!("{}…", words[..10].join(" "))
    }
}

/// How long the saved research report should be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResearchDepth {
    /// A brief overview and only the sources that were actually found.
    Short,
    /// A multi-section report that keeps every gathered finding.
    Detailed,
    /// The detailed report, plus what was uncertain, disagreed, or not found.
    VeryDetailed,
}

/// One clickable way to continue the same research question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResearchDepthChoice {
    /// Words on the button.
    pub label: String,
    /// Full chat prompt. It carries the original question and the chosen depth.
    pub prompt: String,
}

/// The one question shown before research starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResearchDepthAsk {
    pub question: String,
    pub choices: Vec<ResearchDepthChoice>,
}

/// Whether to ask, or to research at a known depth.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DepthDecision {
    Ask(ResearchDepthAsk),
    Proceed {
        /// The question, without a depth sentence this app appended.
        question: String,
        depth: ResearchDepth,
    },
}

/// What one research goal found. The saved report keeps this text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResearchFinding {
    pub goal: String,
    pub text: String,
}

/// Gathered notes the report is built from. A short model rewrite cannot replace them.
#[derive(Debug, Clone, Copy)]
pub struct ResearchReportInput<'a> {
    pub question: &'a str,
    pub depth: ResearchDepth,
    pub findings: &'a [ResearchFinding],
    pub deliverables: &'a [String],
    pub failed_goals: &'a [String],
    /// The model's final write-up. It may be a single short paragraph.
    pub model_draft: &'a str,
}

const DEPTH_QUESTION: &str = "How long should this research be?";

/// Decides whether an interactive run must ask, and which depth to write.
///
/// A depth already written in the request is used at once. A run that cannot
/// wait for a person (`unattended`) does not ask; with no depth written down
/// it writes a detailed report.
pub fn decide_research_depth(prompt: &str, unattended: bool) -> DepthDecision {
    let trimmed = prompt.trim();
    if let Some((question, depth)) = peel_appended_depth(trimmed) {
        return DepthDecision::Proceed {
            question: question.to_owned(),
            depth,
        };
    }
    if let Some(depth) = stated_depth(trimmed) {
        return DepthDecision::Proceed {
            question: trimmed.to_owned(),
            depth,
        };
    }
    if unattended {
        return DepthDecision::Proceed {
            question: trimmed.to_owned(),
            depth: ResearchDepth::Detailed,
        };
    }
    DepthDecision::Ask(ResearchDepthAsk {
        question: DEPTH_QUESTION.to_owned(),
        choices: vec![
            depth_choice(trimmed, ResearchDepth::Short, "A short overview"),
            depth_choice(
                trimmed,
                ResearchDepth::Detailed,
                "A detailed report (Recommended)",
            ),
            depth_choice(
                trimmed,
                ResearchDepth::VeryDetailed,
                "A very detailed report",
            ),
        ],
    })
}

/// Phones show chat records without the desktop's clarification buttons.
pub fn phone_research_prompt(question: &str) -> Option<String> {
    match decide_research_depth(question, false) {
        DepthDecision::Ask(_) => Some(depth_choice(question, ResearchDepth::Detailed, "").prompt),
        DepthDecision::Proceed { .. } => None,
    }
}

fn depth_choice(question: &str, depth: ResearchDepth, label: &str) -> ResearchDepthChoice {
    let mark = match depth {
        ResearchDepth::Short => "Write a short summary.",
        ResearchDepth::Detailed => "Write a detailed report.",
        ResearchDepth::VeryDetailed => "Write a very detailed report.",
    };
    ResearchDepthChoice {
        label: label.to_owned(),
        prompt: format!("/{DEEP_RESEARCH_SKILL} {question}\n\n{mark}"),
    }
}

/// Our own follow-up ends with a blank line and one of these sentences.
/// A person's question that merely ends with the same words is left as they wrote it.
fn peel_appended_depth(prompt: &str) -> Option<(&str, ResearchDepth)> {
    const MARKS: &[(&str, ResearchDepth)] = &[
        ("Write a very detailed report.", ResearchDepth::VeryDetailed),
        ("Write a detailed report.", ResearchDepth::Detailed),
        ("Write a short summary.", ResearchDepth::Short),
    ];
    for (mark, depth) in MARKS {
        let Some(head) = prompt.strip_suffix(mark) else {
            continue;
        };
        if head.trim().is_empty() || !head.ends_with("\n\n") {
            continue;
        }
        return Some((head.trim(), *depth));
    }
    None
}

fn stated_depth(text: &str) -> Option<ResearchDepth> {
    let lower = text.to_ascii_lowercase();
    if phrase_at(
        &lower,
        &[
            "very detailed",
            "exhaustive",
            "as much detail as possible",
            "leave nothing out",
        ],
    )
    .is_some()
    {
        return Some(ResearchDepth::VeryDetailed);
    }
    let short_at = last_at(
        phrase_at(
            &lower,
            &[
                "short summary",
                "short overview",
                "short report",
                "quick overview",
                "quick summary",
                "in brief",
                "tl;dr",
                "tldr",
                "keep it short",
            ],
        ),
        word_at(&lower, &["brief", "concise"]),
    );
    let detailed_at = last_at(
        phrase_at(
            &lower,
            &[
                "in depth",
                "in-depth",
                "detailed report",
                "in detail",
                "full report",
            ],
        ),
        word_not_after(&lower, "detailed", "very"),
    );
    match (short_at, detailed_at) {
        (Some(short), Some(detailed)) => Some(if detailed > short {
            ResearchDepth::Detailed
        } else {
            ResearchDepth::Short
        }),
        (Some(_), None) => Some(ResearchDepth::Short),
        (None, Some(_)) => Some(ResearchDepth::Detailed),
        (None, None) => None,
    }
}

fn last_at(left: Option<usize>, right: Option<usize>) -> Option<usize> {
    match (left, right) {
        (Some(left), Some(right)) => Some(left.max(right)),
        (Some(at), None) | (None, Some(at)) => Some(at),
        (None, None) => None,
    }
}

fn phrase_at(text: &str, phrases: &[&str]) -> Option<usize> {
    phrases.iter().filter_map(|phrase| text.rfind(phrase)).max()
}

fn word_at(text: &str, words: &[&str]) -> Option<usize> {
    words.iter().filter_map(|word| last_word(text, word)).max()
}

/// Last place `word` stands alone, ignoring a match that follows `prefix`.
fn word_not_after(text: &str, word: &str, prefix: &str) -> Option<usize> {
    let mut last = None;
    let mut index = 0;
    while index < text.len() {
        let Some(found) = text[index..].find(word) else {
            break;
        };
        let at = index + found;
        let end = at + word.len();
        let before_ok = text[..at]
            .chars()
            .next_back()
            .is_none_or(|ch| !ch.is_ascii_alphanumeric());
        let after_ok = text[end..]
            .chars()
            .next()
            .is_none_or(|ch| !ch.is_ascii_alphanumeric());
        if before_ok && after_ok && !text[..at].trim_end().ends_with(prefix) {
            last = Some(at);
        }
        index = end;
    }
    last
}

fn last_word(text: &str, word: &str) -> Option<usize> {
    word_not_after(text, word, "\u{0}")
}

/// Builds the document that is saved. Detailed and very detailed keep every
/// finding even when `model_draft` is only a short paragraph. Short keeps a
/// brief overview and sources that appear in the findings, never a source
/// the draft invented.
pub fn assemble_research_document(input: ResearchReportInput<'_>) -> String {
    let sources = gather_sources(input.findings, input.deliverables);
    let title = research_board_title(input.question);
    match input.depth {
        ResearchDepth::Short => assemble_short(&title, input, &sources),
        ResearchDepth::Detailed | ResearchDepth::VeryDetailed => {
            assemble_long(&title, input, &sources)
        }
    }
}

fn assemble_short(title: &str, input: ResearchReportInput<'_>, sources: &[Source]) -> String {
    let allowed = sources
        .iter()
        .map(|source| source.url.as_str())
        .collect::<Vec<_>>();
    let overview = cleaned_overview(input.model_draft, &allowed).unwrap_or_else(|| {
        input
            .findings
            .iter()
            .find_map(|finding| {
                let sentence = first_sentence(&finding.text);
                (!sentence.is_empty()).then_some(sentence)
            })
            .unwrap_or_else(|| "Nothing was found to summarise.".to_owned())
    });
    let mut document = format!("# {title}\n\n{overview}\n");
    push_sources(&mut document, sources);
    document
}

fn assemble_long(title: &str, input: ResearchReportInput<'_>, sources: &[Source]) -> String {
    let allowed = sources
        .iter()
        .map(|source| source.url.as_str())
        .collect::<Vec<_>>();
    let mut document = format!("# {title}\n\n");
    if let Some(overview) = cleaned_overview(input.model_draft, &allowed)
        && overview.chars().count() >= 40
    {
        document.push_str("## Overview\n\n");
        document.push_str(&overview);
        document.push_str("\n\n");
    }
    if input.findings.is_empty() {
        document.push_str("## What was found\n\nNo findings were written down.\n\n");
    }
    for finding in input.findings {
        document.push_str("## ");
        document.push_str(&single_line(&finding.goal));
        document.push_str("\n\n");
        document.push_str(finding.text.trim());
        document.push_str("\n\n");
    }
    for deliverable in input.deliverables {
        let text = deliverable.trim();
        if text.is_empty() {
            continue;
        }
        document.push_str("## Pulled together\n\n");
        document.push_str(text);
        document.push_str("\n\n");
    }
    push_sources(&mut document, sources);
    if input.depth == ResearchDepth::VeryDetailed {
        document.push_str("## What was uncertain, disagreed, or not found\n\n");
        document.push_str(&uncertainty_section(input));
        document.push('\n');
    }
    document
}

fn uncertainty_section(input: ResearchReportInput<'_>) -> String {
    let mut lines = Vec::new();
    for finding in input.findings {
        for sentence in uncertainty_sentences(&finding.text) {
            if !lines.iter().any(|line| line == &sentence) {
                lines.push(sentence);
            }
        }
    }
    for goal in input.failed_goals {
        let goal = single_line(goal);
        if !goal.is_empty() {
            lines.push(format!("Could not finish: {goal}"));
        }
    }
    if lines.is_empty() {
        return "The notes did not mark anything as uncertain, disagreed, or missing.".to_owned();
    }
    lines
        .into_iter()
        .map(|line| format!("- {line}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn uncertainty_sentences(text: &str) -> Vec<String> {
    const MARKS: &[&str] = &[
        "uncertain",
        "unclear",
        "disagree",
        "disagreed",
        "not found",
        "could not find",
        "couldn't find",
        "unknown",
        "conflict",
        "missing",
        "no information",
    ];
    split_sentences(text)
        .into_iter()
        .filter(|sentence| {
            let lower = sentence.to_ascii_lowercase();
            MARKS.iter().any(|mark| lower.contains(mark))
        })
        .map(|sentence| truncate_chars(sentence.trim(), 400))
        .filter(|sentence| !sentence.is_empty())
        .collect()
}

fn split_sentences(text: &str) -> Vec<String> {
    let mut sentences = Vec::new();
    let mut current = String::new();
    for ch in text.chars() {
        if ch == '\n' {
            if !current.trim().is_empty() {
                sentences.push(current.trim().to_owned());
            }
            current.clear();
            continue;
        }
        current.push(ch);
        if matches!(ch, '.' | '!' | '?') {
            if !current.trim().is_empty() {
                sentences.push(current.trim().to_owned());
            }
            current.clear();
        }
    }
    if !current.trim().is_empty() {
        sentences.push(current.trim().to_owned());
    }
    sentences
}

struct Source {
    title: String,
    url: String,
}

fn gather_sources(findings: &[ResearchFinding], deliverables: &[String]) -> Vec<Source> {
    let mut sources = Vec::new();
    for finding in findings {
        push_line_sources(&mut sources, &finding.text);
    }
    for deliverable in deliverables {
        push_line_sources(&mut sources, deliverable);
    }
    sources
}

fn push_line_sources(sources: &mut Vec<Source>, text: &str) {
    for line in text.lines() {
        for url in urls_in(line) {
            if sources.iter().any(|source| source.url == url) {
                continue;
            }
            sources.push(Source {
                title: source_title(line, &url),
                url,
            });
        }
    }
}

fn source_title(line: &str, url: &str) -> String {
    let before = line.split(url).next().unwrap_or("").trim();
    let title = before
        .trim_matches(|ch: char| {
            ch.is_whitespace()
                || matches!(
                    ch,
                    '-' | '*' | '•' | '—' | '–' | ':' | '|' | '[' | ']' | '(' | ')'
                )
        })
        .trim();
    if title.is_empty() {
        url.to_owned()
    } else {
        single_line(title)
    }
}

fn urls_in(text: &str) -> Vec<String> {
    let mut urls = Vec::new();
    let mut index = 0;
    while index < text.len() {
        let http = text[index..].find("http://").map(|at| index + at);
        let https = text[index..].find("https://").map(|at| index + at);
        let start = match (http, https) {
            (Some(http), Some(https)) => http.min(https),
            (Some(http), None) => http,
            (None, Some(https)) => https,
            (None, None) => break,
        };
        let tail = &text[start..];
        let end = tail
            .find(|ch: char| ch.is_whitespace() || matches!(ch, '<' | '>' | '"' | '\'' | ')' | ']'))
            .unwrap_or(tail.len());
        let url = tail[..end]
            .trim_end_matches(['.', ',', ';', ':', '!', '?'])
            .to_owned();
        if url.len() > "https://".len() {
            urls.push(url);
        }
        index = start + end.max(1);
    }
    urls
}

fn cleaned_overview(draft: &str, allowed_urls: &[&str]) -> Option<String> {
    let mut kept = Vec::new();
    for line in draft.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            if !kept.is_empty() {
                break;
            }
            continue;
        }
        let invented = urls_in(trimmed)
            .into_iter()
            .any(|url| !allowed_urls.contains(&url.as_str()));
        if invented {
            continue;
        }
        kept.push(trimmed.to_owned());
    }
    let paragraph = kept.join(" ");
    let paragraph = paragraph.trim();
    if paragraph.is_empty() {
        None
    } else {
        Some(truncate_chars(paragraph, 500))
    }
}

fn push_sources(document: &mut String, sources: &[Source]) {
    if sources.is_empty() {
        return;
    }
    document.push_str("## Sources\n\n");
    for source in sources {
        document.push_str("- ");
        document.push_str(&source.title);
        document.push_str(" — ");
        document.push_str(&source.url);
        document.push('\n');
    }
    document.push('\n');
}

fn single_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// One plain sentence of what a finished goal found, shown on the board.
pub fn finding_note(text: &str) -> String {
    let sentence = first_sentence(text);
    if sentence.is_empty() {
        "Nothing was written down for this goal.".to_owned()
    } else {
        sentence
    }
}

fn first_sentence(text: &str) -> String {
    let Some(line) = text.lines().map(str::trim).find(|line| {
        let body = line.trim_start_matches(['-', '*', '•']).trim();
        !body.is_empty()
            && !body.starts_with('#')
            && !body.to_ascii_lowercase().starts_with("source")
    }) else {
        return String::new();
    };
    let mut end = line.len();
    for (index, ch) in line.char_indices() {
        if matches!(ch, '!' | '?') || (ch == '.' && !decimal_point(line, index)) {
            end = index + ch.len_utf8();
            break;
        }
    }
    truncate_chars(line[..end].trim(), 220)
}

/// A dot between digits is part of a number (`2.4`), not the end of the sentence.
fn decimal_point(line: &str, index: usize) -> bool {
    let prev_digit = line[..index]
        .chars()
        .next_back()
        .is_some_and(|ch| ch.is_ascii_digit());
    let next_digit = line[index + 1..]
        .chars()
        .next()
        .is_some_and(|ch| ch.is_ascii_digit());
    prev_digit && next_digit
}

/// The document card is desktop-only. Keep the complete answer and sources
/// in the conversation so history and paired devices can read them too.
pub fn research_closing(document: &str) -> String {
    format!("{document}\n\nA copy is saved in Artifacts.")
}

fn truncate_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let cut = text
        .char_indices()
        .nth(max)
        .map_or(text.len(), |(index, _)| index);
    format!("{}…", text[..cut].trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writing_progress_names_the_goal_or_the_document_and_counts_words() {
        let mut board = ResearchBoard::planning("UAE company");
        board.with_plan(
            parse_research_plan("- [DELIVERABLE] Synthesise findings into a step-by-step guide")
                .into_iter()
                .map(ParsedResearchGoal::into_goal)
                .collect(),
        );
        let id = board.goals[0].id.clone();
        board.report_writing(Some(&id), 1);
        assert_eq!(
            board.status,
            "Writing: Synthesise findings into a step-by-step guide · 1 word so far"
        );
        board.report_writing(None, 350);
        assert_eq!(
            board.status,
            "Writing your research document… 350 words so far"
        );
        board.report_writing(Some("missing"), 2);
        assert_eq!(
            board.status,
            "Writing your research document… 2 words so far"
        );
    }

    #[test]
    fn tagged_plan_splits_research_and_deliverable() {
        let plan = "\
- [RESEARCH] Investigate heat pump efficiency in cold climates
- [RESEARCH] Compare running costs vs gas boilers
* [DELIVERABLE] Write a side-by-side summary for homeowners
";
        let goals = parse_research_plan(plan);
        assert_eq!(goals.len(), 3);
        assert_eq!(goals[0].kind, ResearchGoalKind::Research);
        assert!(goals[0].text.contains("heat pump"));
        assert_eq!(goals[2].kind, ResearchGoalKind::Deliverable);
        assert_eq!(goals[0].index, 0);
        assert_eq!(goals[2].index, 2);
    }

    #[test]
    fn untagged_bullets_become_research_goals() {
        let plan = "\
1. Look up recent heat pump subsidies
2. Check typical install costs for a small home
";
        let goals = parse_research_plan(plan);
        assert_eq!(goals.len(), 2);
        assert!(goals.iter().all(|g| g.kind == ResearchGoalKind::Research));
        assert!(goals[0].text.contains("subsidies"));
    }

    #[test]
    fn board_lanes_and_transitions() {
        let mut board = ResearchBoard::planning("Heat pumps");
        assert_eq!(board.phase, ResearchPhase::Planning);
        let goals: Vec<_> = parse_research_plan(
            "- [RESEARCH] Goal one about heat pumps today\n- [RESEARCH] Goal two about gas boilers now\n- [DELIVERABLE] Write the homeowner summary document",
        )
        .into_iter()
        .map(ParsedResearchGoal::into_goal)
        .collect();
        board.with_plan(goals);
        assert_eq!(board.phase, ResearchPhase::Researching);
        assert_eq!(board.lanes().waiting.len(), 3);
        board.set("goal-0", ResearchGoalState::Working);
        board.set("goal-1", ResearchGoalState::Working);
        assert_eq!(board.working_count(), 2);
        assert_eq!(board.lanes().working.len(), 2);
        board.set("goal-0", ResearchGoalState::Done);
        board.set_note("goal-0", "Found three solid sources");
        board.set("goal-1", ResearchGoalState::Done);
        board.begin_writing();
        assert_eq!(board.phase, ResearchPhase::Writing);
        board.set("goal-2", ResearchGoalState::Working);
        board.set("goal-2", ResearchGoalState::Done);
        board.finish("Your research document is ready");
        assert!(board.finished);
        assert_eq!(board.lanes().done.len(), 3);
        assert_eq!(board.lanes().waiting.len(), 0);
        assert_eq!(board.lanes().working.len(), 0);
    }

    #[test]
    fn skill_detection() {
        assert!(is_deep_research_skill("deep-research"));
        assert!(!is_deep_research_skill("web-search"));
        assert!(skill_requests_deep_research(&["DeepResearchAgent".into()]));
        assert!(!skill_requests_deep_research(&["WebSearchAgent".into()]));
    }

    #[test]
    fn no_depth_cue_asks_before_any_research_and_a_choice_does_not_ask_again() {
        let decision = decide_research_depth("Compare heat pumps vs gas boilers", false);
        let DepthDecision::Ask(ask) = decision else {
            panic!("an interactive request with no depth must ask, not search or save");
        };
        assert_eq!(ask.question, "How long should this research be?");
        assert_eq!(
            ask.choices
                .iter()
                .map(|choice| choice.label.as_str())
                .collect::<Vec<_>>(),
            [
                "A short overview",
                "A detailed report (Recommended)",
                "A very detailed report",
            ]
        );
        let chosen = &ask.choices[1];
        assert_eq!(
            phone_research_prompt("Compare heat pumps vs gas boilers").as_deref(),
            Some(chosen.prompt.as_str())
        );
        assert_eq!(
            phone_research_prompt("Write a short overview of batteries"),
            None
        );
        assert!(chosen.prompt.contains("Compare heat pumps vs gas boilers"));
        let arguments = chosen
            .prompt
            .trim()
            .strip_prefix("/deep-research")
            .expect("choice continues through the skill")
            .trim();
        match decide_research_depth(arguments, false) {
            DepthDecision::Proceed { question, depth } => {
                assert_eq!(depth, ResearchDepth::Detailed);
                assert_eq!(question, "Compare heat pumps vs gas boilers");
            }
            DepthDecision::Ask(_) => panic!("choosing a depth must not ask again"),
        }
    }

    #[test]
    fn stated_depth_and_an_unattended_run_do_not_ask() {
        let cases = [
            (
                "Give me a brief comparison of heat pumps",
                false,
                ResearchDepth::Short,
            ),
            (
                "I want a short summary of boiler costs",
                false,
                ResearchDepth::Short,
            ),
            (
                "Compare heat pumps in depth for a small home",
                false,
                ResearchDepth::Detailed,
            ),
            (
                "Write a detailed report on heat pumps",
                false,
                ResearchDepth::Detailed,
            ),
            (
                "I want a very detailed report on heat pumps",
                false,
                ResearchDepth::VeryDetailed,
            ),
            (
                "An exhaustive look at heat pump subsidies",
                false,
                ResearchDepth::VeryDetailed,
            ),
            (
                "Compare heat pumps vs gas boilers",
                true,
                ResearchDepth::Detailed,
            ),
        ];
        for (prompt, unattended, depth) in cases {
            match decide_research_depth(prompt, unattended) {
                DepthDecision::Proceed {
                    depth: got,
                    question,
                } => {
                    assert_eq!(got, depth, "{prompt}");
                    assert!(!question.is_empty(), "{prompt}");
                }
                DepthDecision::Ask(_) => panic!("must not ask for {prompt}"),
            }
        }
    }

    fn sample_findings() -> Vec<ResearchFinding> {
        vec![
            ResearchFinding {
                goal: "Investigate heat pump efficiency ratings".into(),
                text: "Cold-climate heat pumps keep a COP of 2.4 at -7C. It is uncertain whether subsidies cover installation.\n\nSources:\n- Efficiency Lab — https://example.test/cop-cold\n".into(),
            },
            ResearchFinding {
                goal: "Compare running costs versus gas boilers".into(),
                text: "A heat pump costs about 40 percent less to run than a gas boiler. Researchers disagree on the payback year.\n\nSources:\n- Home Energy — https://example.test/running-cost\n".into(),
            },
        ]
    }

    #[test]
    fn a_thin_rewrite_does_not_replace_detailed_or_very_detailed_findings() {
        let findings = sample_findings();
        let failed = vec!["Check local installer wait times".to_owned()];
        for depth in [ResearchDepth::Detailed, ResearchDepth::VeryDetailed] {
            let document = assemble_research_document(ResearchReportInput {
                question: "Compare heat pumps vs gas boilers",
                depth,
                findings: &findings,
                deliverables: &[],
                failed_goals: &failed,
                model_draft: "Too short.",
            });
            assert!(
                document.contains("COP of 2.4"),
                "finding kept at {depth:?}: {document}"
            );
            assert!(
                document.contains("https://example.test/cop-cold"),
                "{document}"
            );
            assert!(document.contains("40 percent"), "{document}");
            assert!(
                document.contains("https://example.test/running-cost"),
                "{document}"
            );
            assert!(document.contains("## "), "{document}");
            assert!(
                !document.trim().eq_ignore_ascii_case("Too short."),
                "{document}"
            );
            if depth == ResearchDepth::VeryDetailed {
                assert!(
                    document.contains("uncertain whether subsidies"),
                    "{document}"
                );
                assert!(document.contains("disagree on the payback"), "{document}");
                assert!(
                    document.contains("Could not finish: Check local installer wait times"),
                    "{document}"
                );
                assert!(
                    document.contains("What was uncertain, disagreed, or not found"),
                    "{document}"
                );
            }
        }
    }

    #[test]
    fn a_short_report_omits_the_full_findings_and_does_not_invent_a_source() {
        let findings = sample_findings();
        let document = assemble_research_document(ResearchReportInput {
            question: "Compare heat pumps vs gas boilers",
            depth: ResearchDepth::Short,
            findings: &findings,
            deliverables: &[],
            failed_goals: &[],
            model_draft: "See https://invented.example/nope for a longer version.",
        });
        assert!(!document.contains("invented.example"), "{document}");
        assert!(
            !document.contains("https://invented.example/nope"),
            "{document}"
        );
        assert!(
            document.contains("https://example.test/cop-cold"),
            "{document}"
        );
        assert!(
            document.contains("https://example.test/running-cost"),
            "{document}"
        );
        assert!(
            !document.contains("Researchers disagree"),
            "short may omit the full findings: {document}"
        );
    }

    #[test]
    fn a_goal_note_and_the_closing_use_what_was_found() {
        let note =
            finding_note("Cold-climate heat pumps keep a COP of 2.4 at -7C. More detail follows.");
        assert_eq!(note, "Cold-climate heat pumps keep a COP of 2.4 at -7C.");
        assert_ne!(note, "Done");
        assert_ne!(note, "Findings ready");
        let document = assemble_research_document(ResearchReportInput {
            question: "Compare heat pumps",
            depth: ResearchDepth::Detailed,
            findings: &sample_findings(),
            deliverables: &[],
            failed_goals: &[],
            model_draft: "Too short.",
        });
        let closing = research_closing(&document);
        assert!(closing.contains("COP of 2.4"), "{closing}");
        assert!(closing.contains(&document));
        let long = format!(
            "{}\n## Sources\nhttps://example.org",
            "Details. ".repeat(100)
        );
        assert!(research_closing(&long).contains(&long));
        assert!(!closing.to_ascii_lowercase().contains("persona"));
        assert!(!closing.to_ascii_lowercase().contains("export"));
    }
}
