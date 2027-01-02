//! Native AG-UI (Agent-User Interaction) domain types and chat message primitives.
//!
//! `sovra-adk` translates `adk-ui` (`ag_ui` / `a2ui`) surfaces and `adk-core` events
//! into these pure, deterministic types so `sovra-ui` can render them natively in GPUI.

use std::ops::{Deref, DerefMut};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

/// Role of a participant in a conversation thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageRole {
    User,
    Assistant,
}

/// Execution state of a step inside an AG-UI build or workflow checklist.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BuildStepState {
    Pending,
    InProgress,
    Completed,
}

/// A single step inside an AG-UI live progress checklist.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BuildStep {
    pub label: String,
    pub state: BuildStepState,
}

/// Interactive clarification prompt chip rendered inline in AG-UI streams.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ClarifyChip {
    pub label: String,
    pub prompt: String,
}

impl ClarifyChip {
    /// What a press sends as the person's message. Sovra begins some of these with a
    /// shortcut of its own. Any other `/name` in it is the AI's, and starts and names
    /// nothing.
    pub fn message(&self) -> String {
        let research = format!("/{} ", crate::DEEP_RESEARCH_SKILL);
        let own = [crate::screens::CHANGE_REQUEST, research.as_str()]
            .into_iter()
            .find(|own| self.prompt.starts_with(own))
            .unwrap_or_default();
        let rest = crate::skills::without_shortcuts(&self.prompt[own.len()..]);
        format!("{own}{rest}")
    }
}

/// Native AG-UI surface widget attached to an assistant message.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AgUiWidget {
    /// Read-only board reference from a tool answer; grants no device access.
    GpioDiagram { board_id: String },
    /// The Pi selected for this conversation; a reference map, never live IO.
    RaspberryPi {
        service_id: String,
        board_id: String,
    },
    /// A complete ADK-UI surface delivered over the AG-UI custom event profile.
    Components {
        surface_id: String,
        version: u64,
        components: Vec<UiComponent>,
    },
    /// Live "Building your personal AI..." progress card from the main chat design.
    BuildProgress {
        title: String,
        subtitle: String,
        steps: Vec<BuildStep>,
        footer_quote: String,
    },
    /// Interactive follow-up chips (`[[CLARIFY]]` / `ag_ui` prompt suggestions).
    ClarifyChips {
        question: String,
        chips: Vec<ClarifyChip>,
    },
    /// Structured status / surface update emitted via `adk-ui` (`ag_ui` profile).
    SurfaceCard {
        surface_id: String,
        title: String,
        summary: String,
    },
    /// Live team card: AG-UI `ACTIVITY_SNAPSHOT` content for a team run.
    TeamActivity(crate::teams::TeamActivity),
    /// In-chat research steps, progress and sources.
    ResearchBoard(crate::research::ResearchBoard),
    /// Source preview while code is being written; never executed in the app.
    CodeWriting {
        language: String,
        content: String,
        /// Present only after the storage port acknowledges this source.
        #[serde(default)]
        artifact_id: Option<String>,
    },
    /// The live agent-loop log for this reply: each step, helpers side by side.
    WorkLog(crate::work::WorkActivity),
    /// An artifact an agent saved during the turn, shown as a card to open it.
    ArtifactSaved {
        artifact_id: String,
        title: String,
        artifact_kind: crate::artifacts::ArtifactKind,
    },
    /// A rich inline recording, artifact, project document, or attachment card.
    MediaItem(crate::chat_media::ChatMediaItem),
    /// A computer-pool card: setup steps, the computers, or a job.
    Pool(crate::pool::PoolCard),
    /// The chat helper's offer to start this work in Code. Nothing happens until the
    /// person presses **Open in Code**, which asks where to save it first.
    CodeOffer(crate::code::entry::CodeOffer),
    /// A short form of choices, answered before a screen is made.
    ScreenQuestions(crate::screens::ScreenQuestions),
    /// In-chat prompt and live step-by-step progress card for installing or
    /// connecting a required connector or official plugin.
    ConnectorSetup(crate::skills::ConnectorSetup),
    /// The plan for a new workflow, with **Build it**, **Change the plan** and
    /// **Not now**. Only a press of **Build it** lets the helper build.
    WorkflowPlan(crate::workflow_builder::PlanCard),
    /// What came of sending a workflow's name in this chat. The message's own
    /// words say it; this is what they are about, and leads to the run.
    WorkflowRun(crate::workflow_chat::RunByName),
}

/// Live activity payload for AG-UI `ACTIVITY_SNAPSHOT` (team card or research board).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "activity_type", rename_all = "snake_case")]
pub enum LiveActivity {
    /// Moderated team chat (`activityType: "sovra.team"`).
    #[serde(rename = "sovra.team")]
    Team(crate::teams::TeamActivity),
    /// Parallel deep research board (`activityType: "sovra.research"`).
    #[serde(rename = "sovra.research")]
    Research(crate::research::ResearchBoard),
    /// The agent loop's live steps (`activityType: "sovra.work"`).
    #[serde(rename = "sovra.work")]
    Work(crate::work::WorkActivity),
    #[serde(rename = "sovra.code")]
    CodeWriting {
        language: String,
        content: String,
        /// Present only after the storage port acknowledges this source.
        #[serde(default)]
        artifact_id: Option<String>,
    },
}

/// Who wrote a message when it was not the default assistant: a team member.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Speaker {
    pub member_id: String,
    pub name: String,
    pub icon: String,
    pub role: String,
}

/// How an AG-UI subagent invocation ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubagentOutcome {
    Success,
    /// The member chose not to speak (`<pass/>`); nothing was shown.
    Passed,
    Failed,
}

/// The AG-UI protocol events Sovra streams for multi-agent runs, typed instead of
/// JSON (<https://docs.ag-ui.com/concepts/events>). Field names follow the spec;
/// `subagent_run_id` attributes a message to one team member's invocation.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "type", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AgUiEvent {
    RunStarted {
        run_id: String,
    },
    /// Replaces the activity message `message_id` (team card or research board).
    ActivitySnapshot {
        message_id: String,
        activity: LiveActivity,
    },
    SubagentStarted {
        subagent_run_id: String,
        /// The member handle; `speaker` carries how to show it.
        name: String,
        description: String,
        speaker: Speaker,
    },
    TextMessageStart {
        message_id: String,
        subagent_run_id: Option<String>,
    },
    TextMessageContent {
        message_id: String,
        delta: String,
    },
    TextMessageEnd {
        message_id: String,
    },
    SubagentFinished {
        subagent_run_id: String,
        outcome: SubagentOutcome,
    },
    RunFinished {
        run_id: String,
    },
    RunError {
        message: String,
    },
}

/// Immutable execution identity retained with a reply, independently of current selection.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ResponseModel {
    pub model_id: String,
    pub name: String,
    pub provider: String,
    /// Why this model answered when choosing by difficulty, for example
    /// "Complex question · Think hard". `None` for a single chat model.
    #[serde(default)]
    pub route: Option<String>,
}

/// A single message in the main chat conversation stream.
///
/// A copy shares what is in it. The chat on screen, the same chat in the list and the copies
/// that are sent away to be saved hold each message once, and to copy a chat costs next to
/// nothing however much was said in it.
///
/// Its [`MessageParts`] are read and written as if they were its own. A message that has a
/// copy takes its parts for itself when it is first written to, so look before writing where
/// a whole chat is gone through: `for widget in &mut message.widgets` is a write.
#[derive(PartialEq, Eq)]
pub struct ChatMessage(Arc<MessageParts>);

/// What is in a [`ChatMessage`].
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MessageParts {
    pub id: String,
    pub role: MessageRole,
    pub author: String,
    pub timestamp: String,
    pub text: String,
    /// An immutable saved source, attached only after durable admission.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<crate::EpisodeId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occurred_at: Option<crate::Timestamp>,
    pub widgets: Vec<AgUiWidget>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<crate::files::Attachment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<ResponseModel>,
    /// The model's visible reasoning, streamed before (or between) answer text.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub thinking: String,
    /// How long the model had been working when its latest reasoning arrived.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_ms: Option<u64>,
    /// The team member who wrote this reply; `None` for Sovra itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker: Option<Speaker>,
    /// On a message of the person: the group whose words the answer to it can hold. On
    /// a line a workflow wrote: the group whose words that line can hold.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<crate::group::GroupId>,
    /// Beside `group`: who in that group sees the notes the answer was written with.
    #[serde(default, skip_serializing_if = "crate::chat_group::SeenBy::is_me")]
    pub group_seen_by: crate::chat_group::SeenBy,
    /// On a message of the person: it was sent from a phone, where the group this
    /// chat is for cannot be seen.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub from_phone: bool,
    /// On a message of the person: nobody typed it, and `group` is also whose words it can
    /// hold itself. An AI wrote them for that group: a task, or a button under an answer.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub words_of_group: bool,
    /// On a message of the person: they sent these words from a message box. A button,
    /// a task and a message from before this was written down have no such mark: their
    /// words can be the AI's or somebody else's.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub typed: bool,
}

impl Clone for ChatMessage {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }

    /// Bringing a copy of a chat up to date goes through all of it, and nearly every message
    /// is as it was.
    fn clone_from(&mut self, source: &Self) {
        if !self.is_shared_with(source) {
            self.0 = Arc::clone(&source.0);
        }
    }
}

impl Deref for ChatMessage {
    type Target = MessageParts;

    fn deref(&self) -> &MessageParts {
        &self.0
    }
}

impl DerefMut for ChatMessage {
    fn deref_mut(&mut self) -> &mut MessageParts {
        Arc::make_mut(&mut self.0)
    }
}

impl From<MessageParts> for ChatMessage {
    fn from(parts: MessageParts) -> Self {
        Self(Arc::new(parts))
    }
}

impl std::fmt::Debug for ChatMessage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(&self.0, f)
    }
}

// Saved as its parts, and nothing about the sharing.
impl Serialize for ChatMessage {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        MessageParts::serialize(&self.0, serializer)
    }
}

impl<'de> Deserialize<'de> for ChatMessage {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        MessageParts::deserialize(deserializer).map(Self::from)
    }
}

impl MessageParts {
    pub fn mark_from(&mut self, from: crate::chat_group::FromGroup) {
        (self.group, self.group_seen_by) = (Some(from.group), from.seen_by);
    }

    /// What the answer to a message of the person, or a line of a workflow, can hold of
    /// a group.
    pub fn from_group(&self) -> Option<crate::chat_group::FromGroup> {
        self.group.map(|group| crate::chat_group::FromGroup {
            group,
            seen_by: self.group_seen_by,
        })
    }

    /// The person did not type the words, and they can hold what `from` says.
    pub fn words_are_from(&mut self, from: crate::chat_group::FromGroup) {
        self.words_of_group = true;
        self.typed = false;
        self.mark_from(from);
    }

    /// What the message itself can hold of a group, when Sovra knows that by this message
    /// alone. What the person typed is theirs, and an answer goes by its question.
    pub fn words_from(&self) -> Option<crate::chat_group::FromGroup> {
        let own = self.role != MessageRole::User || self.words_of_group;
        self.from_group().filter(|_| own)
    }
}

impl ChatMessage {
    /// Whether one is a copy of the other and neither was written to since.
    pub fn is_shared_with(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// Constructs a new user message bubble.
    pub fn user(
        id: impl Into<String>,
        text: impl Into<String>,
        timestamp: impl Into<String>,
    ) -> Self {
        Self::from(MessageParts {
            id: id.into(),
            role: MessageRole::User,
            author: "AA".to_owned(),
            timestamp: timestamp.into(),
            text: text.into(),
            source: None,
            occurred_at: None,
            widgets: Vec::new(),
            attachments: Vec::new(),
            model: None,
            thinking: String::new(),
            thinking_ms: None,
            speaker: None,
            group: None,
            group_seen_by: crate::chat_group::SeenBy::default(),
            from_phone: false,
            words_of_group: false,
            typed: false,
        })
    }

    /// Constructs a new SOVRA assistant message with optional AG-UI widgets.
    pub fn assistant(
        id: impl Into<String>,
        text: impl Into<String>,
        timestamp: impl Into<String>,
        widgets: Vec<AgUiWidget>,
    ) -> Self {
        Self::from(MessageParts {
            id: id.into(),
            role: MessageRole::Assistant,
            author: "SOVRA".to_owned(),
            timestamp: timestamp.into(),
            text: text.into(),
            source: None,
            occurred_at: None,
            widgets,
            attachments: Vec::new(),
            model: None,
            thinking: String::new(),
            thinking_ms: None,
            speaker: None,
            group: None,
            group_seen_by: crate::chat_group::SeenBy::default(),
            from_phone: false,
            words_of_group: false,
            typed: false,
        })
    }
}

/// Surface ID for the default AG-UI onboarding card shown when no LLM is active.
pub const LLM_SETUP_SURFACE_ID: &str = "llm-setup-guide";

/// Default initial AG-UI build progress widget matching the main chat design.
pub fn default_personal_ai_build_widget() -> AgUiWidget {
    AgUiWidget::BuildProgress {
        title: "Building your personal AI...".to_owned(),
        subtitle: "Analyzing your inputs and configuring your AI in real time.".to_owned(),
        steps: vec![
            BuildStep {
                label: "Understanding your goals and preferences".to_owned(),
                state: BuildStepState::Completed,
            },
            BuildStep {
                label: "Connecting and processing your knowledge".to_owned(),
                state: BuildStepState::Completed,
            },
            BuildStep {
                label: "Learning your writing style".to_owned(),
                state: BuildStepState::Completed,
            },
            BuildStep {
                label: "Configuring behaviour and guardrails".to_owned(),
                state: BuildStepState::Completed,
            },
            BuildStep {
                label: "Finalizing and optimizing...".to_owned(),
                state: BuildStepState::InProgress,
            },
        ],
        footer_quote: "\"Your AI is almost ready.\"".to_owned(),
    }
}

/// Default AG-UI surface shown in chat when the user sends a message before any LLM is active.
///
/// Shows the runtime's explanation and a single action to resume guided setup.
/// Without saved connection state, it must not guess which service needs a key.
pub fn default_llm_setup_widget(status_hint: Option<&str>) -> AgUiWidget {
    // An error message is not connection state. The Models page derives the
    // next action from saved preferences instead of guessing from wording.
    AgUiWidget::Components {
        surface_id: LLM_SETUP_SURFACE_ID.to_owned(),
        version: 3,
        components: vec![UiComponent::Card {
            title: "Check your AI setup".to_owned(),
            description: status_hint.unwrap_or("Connect an AI service and choose a model to start chatting. Sovra will guide you through the remaining steps.").to_owned(),
            children: vec![UiComponent::Button {
                label: "Continue setup →".to_owned(),
                action_id: "setup:recommended-models".to_owned(),
                disabled: false,
            }],
        }],
    }
}

/// State-aware AG-UI setup card that ONLY displays the remaining setup step(s).
///
/// - When a key is ALREADY configured (`SetupStage::NeedsModelSelection`), it hides
///   all connection setup options and exclusively guides the user through Step 2: picking a model.
/// - When a model is selected but its connection lacks a key (`SetupStage::NeedsModelKey`),
///   it only asks for that connection's key.
/// - When nothing is connected yet (`SetupStage::NeedsConnection`), it walks through
///   Step 1 with a 1-click browser link to `openrouter.ai/keys`.
pub fn llm_setup_widget_for_stage(
    stage: &crate::models::SetupStage,
    custom_hint: Option<&str>,
) -> AgUiWidget {
    match stage {
        crate::models::SetupStage::NeedsModelSelection {
            connected_service, ..
        } => {
            let hint = custom_hint.map_or_else(
                || format!("✓ {connected_service} is connected. One step left."),
                str::to_owned,
            );
            AgUiWidget::Components {
                surface_id: LLM_SETUP_SURFACE_ID.to_owned(),
                version: 2,
                components: vec![UiComponent::Card {
                    title: "Step 2 of 2 · Pick the AI you want to talk to".to_owned(),
                    description: "Choose one of our suggestions. You'll come straight back here to chat, and a message that is waiting is sent by itself.".to_owned(),
                    children: vec![
                        UiComponent::Alert {
                            title: "Almost there".to_owned(),
                            description: hint,
                        },
                        UiComponent::Row(vec![
                            UiComponent::Button {
                                label: "Pick an AI →".to_owned(),
                                action_id: "setup:recommended-models".to_owned(),
                                disabled: false,
                            },
                            UiComponent::Button {
                                label: "See all chat models".to_owned(),
                                action_id: "setup:choose-model".to_owned(),
                                disabled: false,
                            },
                        ]),
                    ],
                }],
            }
        }
        crate::models::SetupStage::NeedsModelKey {
            model_id,
            connection_name,
            ..
        } => {
            let hint = custom_hint.map_or_else(
                || {
                    format!(
                        "You chose “{model_id}”. {connection_name} needs your key so it can reply."
                    )
                },
                str::to_owned,
            );
            AgUiWidget::Components {
                surface_id: LLM_SETUP_SURFACE_ID.to_owned(),
                version: 2,
                components: vec![UiComponent::Card {
                    title: format!("Almost ready · Add your {connection_name} key"),
                    description: "Paste your key once and you can start chatting straight away."
                        .to_owned(),
                    children: vec![
                        UiComponent::Alert {
                            title: "Your AI is chosen — it just needs your key".to_owned(),
                            description: hint,
                        },
                        UiComponent::Row(vec![UiComponent::Button {
                            label: format!("Add {connection_name} key →"),
                            action_id: "setup:selected-key".to_owned(),
                            disabled: false,
                        }]),
                    ],
                }],
            }
        }
        crate::models::SetupStage::Loading => AgUiWidget::SurfaceCard {
            surface_id: LLM_SETUP_SURFACE_ID.to_owned(),
            title: "Checking your saved setup…".to_owned(),
            summary: "Your saved connections and model choice are loading.".to_owned(),
        },
        crate::models::SetupStage::Ready { active } => AgUiWidget::SurfaceCard {
            surface_id: LLM_SETUP_SURFACE_ID.to_owned(),
            title: "Your AI choice is saved".to_owned(),
            summary: format!("{} is selected. Send a message to try it.", active.model_id),
        },
        crate::models::SetupStage::NeedsConnection => {
            let hint = custom_hint.unwrap_or(
                "1. Get a free key: a website opens where you sign up and copy a key.\n\
                 2. Paste it here, and Sovra is ready to answer.",
            );
            AgUiWidget::Components {
                surface_id: LLM_SETUP_SURFACE_ID.to_owned(),
                version: 1,
                components: vec![UiComponent::Card {
                    title: "First, connect an AI".to_owned(),
                    description: "Sovra needs an AI to answer you. The easiest way takes about \
                        two minutes and has free choices. Your message is kept and sent as soon \
                        as you're done."
                        .to_owned(),
                    children: vec![
                        UiComponent::Alert {
                            title: "Two steps".to_owned(),
                            description: hint.to_owned(),
                        },
                        UiComponent::Row(vec![
                            UiComponent::Button {
                                label: "1. Get a free key (opens a website)".to_owned(),
                                action_id: "setup:open-openrouter-web".to_owned(),
                                disabled: false,
                            },
                            UiComponent::Button {
                                label: "2. Paste my key".to_owned(),
                                action_id: "setup:openrouter-key".to_owned(),
                                disabled: false,
                            },
                        ]),
                        UiComponent::Row(vec![
                            UiComponent::Button {
                                label: "Use a free AI on this computer instead".to_owned(),
                                action_id: "setup:ollama".to_owned(),
                                disabled: false,
                            },
                            UiComponent::Button {
                                label: "Other ways to connect".to_owned(),
                                action_id: "setup:other-ways".to_owned(),
                                disabled: false,
                            },
                        ]),
                    ],
                }],
            }
        }
    }
}

/// One named place on a map. Coordinates are optional: a place that was not
/// located still keeps its name, area and description.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MapPlace {
    pub name: String,
    pub area: String,
    pub description: String,
    /// Millionths of a degree. Absent when this place has no position.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latitude_micro: Option<i32>,
    /// Millionths of a degree. Absent when this place has no position.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub longitude_micro: Option<i32>,
}

impl MapPlace {
    /// What **Ask about this place** sends.
    pub fn question(&self) -> String {
        format!("Tell me about {}", self.name)
    }

    /// Valid `(latitude, longitude)` in degrees, or `None` when either coordinate
    /// is missing or outside real Earth bounds.
    #[must_use]
    pub fn coordinates(&self) -> Option<(f64, f64)> {
        let (lat_m, lon_m) = (self.latitude_micro?, self.longitude_micro?);
        let lat = f64::from(lat_m) / 1_000_000.0;
        let lon = f64::from(lon_m) / 1_000_000.0;
        if lat.is_finite()
            && lon.is_finite()
            && (-90.0..=90.0).contains(&lat)
            && (-180.0..=180.0).contains(&lon)
        {
            Some((lat, lon))
        } else {
            None
        }
    }
}

/// How a comparison of numbers is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChartKind {
    Bar,
    Line,
}

/// One labeled number in a chart.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ChartValue {
    pub label: String,
    /// Thousandths, so a saved chart round-trips without binary fractions.
    pub value_milli: i64,
}

/// A place after coordinates are laid into one box. `x` and `y` run from 0 at
/// the top-left to 1 at the bottom-right. North is up, so a higher latitude has
/// a smaller `y`. Both are absent when the place has no coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedPlace {
    pub name: String,
    pub area: String,
    pub description: String,
    pub x: Option<f64>,
    pub y: Option<f64>,
}

/// Picture bytes the native surface can show. Anything else keeps the name only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PictureKind {
    Png,
    Jpeg,
    Gif,
    Webp,
    Bmp,
    Svg,
}

/// Millionths of a degree, or nothing when the number is not a real location.
#[must_use]
pub fn microdegrees(degrees: f64) -> Option<i32> {
    if !degrees.is_finite() {
        return None;
    }
    let scaled = (degrees * 1_000_000.0).round();
    if !(f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&scaled) {
        return None;
    }
    // `scaled` is a whole number inside the i32 range, which f64 holds exactly.
    #[expect(
        clippy::cast_possible_truncation,
        reason = "scaled is rounded and range-checked to fit in i32"
    )]
    Some(scaled as i32)
}

/// Millionths of a degree for a real Earth latitude (`-90..=90`), or nothing.
#[must_use]
pub fn latitude_micro(degrees: f64) -> Option<i32> {
    if !degrees.is_finite() || !(-90.0..=90.0).contains(&degrees) {
        return None;
    }
    microdegrees(degrees)
}

/// Millionths of a degree for a real Earth longitude (`-180..=180`), or nothing.
#[must_use]
pub fn longitude_micro(degrees: f64) -> Option<i32> {
    if !degrees.is_finite() || !(-180.0..=180.0).contains(&degrees) {
        return None;
    }
    microdegrees(degrees)
}

/// Thousandths of a chart value, or nothing when it is not a finite comparison.
#[must_use]
pub fn thousandths(value: f64) -> Option<i64> {
    // 1e12 * 1000 stays inside the integers f64 represents exactly.
    if !value.is_finite() || value.abs() > 1_000_000_000_000.0 {
        return None;
    }
    let scaled = (value * 1_000.0).round();
    #[expect(
        clippy::cast_possible_truncation,
        reason = "scaled is rounded and capped inside the exact f64 integer range"
    )]
    Some(scaled as i64)
}

/// Lay places into one box. Different coordinates land on different points.
/// A place missing either coordinate keeps its name and description and is not
/// given a point, so the list can still show it.
#[must_use]
pub fn layout_places(places: &[MapPlace]) -> Vec<PlacedPlace> {
    let located: Vec<(f64, f64)> = places
        .iter()
        .filter_map(
            |place| match (place.latitude_micro, place.longitude_micro) {
                (Some(latitude), Some(longitude)) => Some((
                    f64::from(latitude) / 1_000_000.0,
                    f64::from(longitude) / 1_000_000.0,
                )),
                _ => None,
            },
        )
        .collect();
    let latitudes: Vec<f64> = located.iter().map(|point| point.0).collect();
    let longitudes: Vec<f64> = located.iter().map(|point| point.1).collect();
    // Keep pins off the frame so a label still fits.
    let x_of = unit_axis(&longitudes, false);
    let y_of = unit_axis(&latitudes, true);
    places
        .iter()
        .map(|place| {
            let at = match (place.latitude_micro, place.longitude_micro) {
                (Some(latitude), Some(longitude)) => Some((
                    x_of(f64::from(longitude) / 1_000_000.0),
                    y_of(f64::from(latitude) / 1_000_000.0),
                )),
                _ => None,
            };
            PlacedPlace {
                name: place.name.clone(),
                area: place.area.clone(),
                description: place.description.clone(),
                x: at.map(|point| point.0),
                y: at.map(|point| point.1),
            }
        })
        .collect()
}

fn unit_axis(values: &[f64], invert: bool) -> impl Fn(f64) -> f64 {
    const INSET: f64 = 0.12;
    let min = values.iter().copied().fold(f64::INFINITY, f64::min);
    let max = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let span = max - min;
    move |value| {
        let unit = if !span.is_finite() || span == 0.0 {
            0.5
        } else {
            INSET + (value - min) / span * (1.0 - INSET * 2.0)
        };
        if invert { 1.0 - unit } else { unit }
    }
}

/// Recognise a picture by its bytes. A web address is not a picture.
#[must_use]
pub fn picture_kind(bytes: &[u8]) -> Option<PictureKind> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(PictureKind::Png)
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(PictureKind::Jpeg)
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some(PictureKind::Gif)
    } else if bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        Some(PictureKind::Webp)
    } else if bytes.starts_with(b"BM") {
        Some(PictureKind::Bmp)
    } else if svg_document(bytes) {
        Some(PictureKind::Svg)
    } else {
        None
    }
}

fn svg_document(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(512)];
    let text = String::from_utf8_lossy(head);
    let trimmed = text.trim_start_matches('\u{feff}').trim_start();
    let lower = trimmed.to_ascii_lowercase();
    lower.starts_with("<svg") || (lower.starts_with("<?xml") && lower.contains("<svg"))
}

/// Native component vocabulary; no GUI or ADK dependency crosses the domain boundary.
///
/// Saved through [`StoredComponent`]: serde cannot write an internally tagged
/// variant that wraps a list or a string, and chat history stores these as JSON.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(into = "StoredComponent", from = "StoredComponent")]
pub enum UiComponent {
    Text {
        text: String,
        heading: bool,
    },
    Card {
        title: String,
        description: String,
        children: Vec<Self>,
    },
    Row(Vec<Self>),
    Column(Vec<Self>),
    Table {
        headers: Vec<String>,
        rows: Vec<Vec<String>>,
    },
    Code(String),
    Badge(String),
    Alert {
        title: String,
        description: String,
    },
    Progress {
        label: String,
        value: u8,
    },
    Button {
        label: String,
        action_id: String,
        disabled: bool,
    },
    Divider,
    /// Several named places. Coordinates are data for the layout, not a live map.
    Places {
        places: Vec<MapPlace>,
    },
    /// A picture. `bytes` is absent when the source cannot be shown; `name` remains.
    Image {
        name: String,
        bytes: Option<Vec<u8>>,
    },
    /// A comparison of labeled numbers, drawn as bars or a line.
    Chart {
        title: String,
        kind: ChartKind,
        values: Vec<ChartValue>,
    },
}

/// [`UiComponent`] as JSON. Struct variants keep the format replies were already
/// saved in; the four wrapping variants get a named field so they can be saved.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum StoredComponent {
    Text {
        text: String,
        heading: bool,
    },
    Card {
        title: String,
        description: String,
        children: Vec<UiComponent>,
    },
    Row {
        items: Vec<UiComponent>,
    },
    Column {
        items: Vec<UiComponent>,
    },
    Table {
        headers: Vec<String>,
        rows: Vec<Vec<String>>,
    },
    Code {
        code: String,
    },
    Badge {
        label: String,
    },
    Alert {
        title: String,
        description: String,
    },
    Progress {
        label: String,
        value: u8,
    },
    Button {
        label: String,
        action_id: String,
        disabled: bool,
    },
    Divider,
    Places {
        places: Vec<MapPlace>,
    },
    Image {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bytes: Option<Vec<u8>>,
    },
    Chart {
        title: String,
        kind: ChartKind,
        values: Vec<ChartValue>,
    },
}

impl From<UiComponent> for StoredComponent {
    fn from(component: UiComponent) -> Self {
        match component {
            UiComponent::Text { text, heading } => Self::Text { text, heading },
            UiComponent::Card {
                title,
                description,
                children,
            } => Self::Card {
                title,
                description,
                children,
            },
            UiComponent::Row(items) => Self::Row { items },
            UiComponent::Column(items) => Self::Column { items },
            UiComponent::Table { headers, rows } => Self::Table { headers, rows },
            UiComponent::Code(code) => Self::Code { code },
            UiComponent::Badge(label) => Self::Badge { label },
            UiComponent::Alert { title, description } => Self::Alert { title, description },
            UiComponent::Progress { label, value } => Self::Progress { label, value },
            UiComponent::Button {
                label,
                action_id,
                disabled,
            } => Self::Button {
                label,
                action_id,
                disabled,
            },
            UiComponent::Divider => Self::Divider,
            UiComponent::Places { places } => Self::Places { places },
            UiComponent::Image { name, bytes } => Self::Image { name, bytes },
            UiComponent::Chart {
                title,
                kind,
                values,
            } => Self::Chart {
                title,
                kind,
                values,
            },
        }
    }
}

impl From<StoredComponent> for UiComponent {
    fn from(component: StoredComponent) -> Self {
        match component {
            StoredComponent::Text { text, heading } => Self::Text { text, heading },
            StoredComponent::Card {
                title,
                description,
                children,
            } => Self::Card {
                title,
                description,
                children,
            },
            StoredComponent::Row { items } => Self::Row(items),
            StoredComponent::Column { items } => Self::Column(items),
            StoredComponent::Table { headers, rows } => Self::Table { headers, rows },
            StoredComponent::Code { code } => Self::Code(code),
            StoredComponent::Badge { label } => Self::Badge(label),
            StoredComponent::Alert { title, description } => Self::Alert { title, description },
            StoredComponent::Progress { label, value } => Self::Progress { label, value },
            StoredComponent::Button {
                label,
                action_id,
                disabled,
            } => Self::Button {
                label,
                action_id,
                disabled,
            },
            StoredComponent::Divider => Self::Divider,
            StoredComponent::Places { places } => Self::Places { places },
            StoredComponent::Image { name, bytes } => Self::Image { name, bytes },
            StoredComponent::Chart {
                title,
                kind,
                values,
            } => Self::Chart {
                title,
                kind,
                values,
            },
        }
    }
}

#[cfg(test)]
mod shared_message_tests {
    use super::*;

    #[test]
    fn a_chip_starts_only_what_sovra_put_in_front_of_it() {
        let message = |prompt: &str| {
            ClarifyChip {
                label: "Go on".into(),
                prompt: prompt.into(),
            }
            .message()
        };
        for (prompt, sent) in [
            ("/pay-bills now", "pay-bills now"),
            (
                "/build-ui Change my screen: add /pay-bills",
                "/build-ui Change my screen: add pay-bills",
            ),
            (
                "/deep-research Heat pumps\n\nDepth: quick",
                "/deep-research Heat pumps\n\nDepth: quick",
            ),
            ("Yes, go on", "Yes, go on"),
        ] {
            assert_eq!(message(prompt), sent);
        }
    }

    #[test]
    fn a_copy_is_shared_until_one_of_the_two_is_written_to() {
        let mut shown = ChatMessage::user("1", "Is the shed dry?", "Now");
        let saved = shown.clone();
        assert!(saved.is_shared_with(&shown));
        shown.text.push_str(" And warm?");
        assert!(!saved.is_shared_with(&shown));
        assert_eq!(saved.text, "Is the shed dry?");
        assert_eq!(shown.text, "Is the shed dry? And warm?");
        // Nobody else holds it now, so the next word is added where it is.
        let at = std::ptr::from_ref(&*shown);
        shown.text.push('!');
        assert_eq!(at, std::ptr::from_ref(&*shown));
    }

    #[test]
    fn bringing_a_chat_up_to_date_shares_what_changed_and_keeps_the_rest() {
        let message = |at: usize| ChatMessage::user(at.to_string(), "And then?", "Now");
        let mut shown: Vec<ChatMessage> = (0..50).map(message).collect();
        let mut listed = shown.clone();
        shown[49].text.push_str(" Go on.");
        shown.push(message(50));
        listed.clone_from(&shown);
        assert!(listed.len() == 51 && listed.iter().zip(&shown).all(|(a, b)| a.is_shared_with(b)));
    }

    #[test]
    fn it_is_saved_as_the_parts_it_has() {
        let mut message = ChatMessage::assistant("2", "It is.", "Now", Vec::new());
        message.thinking = "Let me look.".into();
        let parts: MessageParts = (*message).clone();
        let saved = serde_json::to_string(&message).unwrap();
        assert_eq!(saved, serde_json::to_string(&parts).unwrap());
        assert_eq!(
            saved,
            r#"{"id":"2","role":"assistant","author":"SOVRA","timestamp":"Now","text":"It is.","widgets":[],"thinking":"Let me look."}"#
        );
        let read: ChatMessage = serde_json::from_str(&saved).unwrap();
        assert_eq!(read, message);
        assert_eq!(format!("{message:?}"), format!("{parts:?}"));
    }
}

#[cfg(test)]
mod setup_tests {
    use super::*;
    use crate::models::{ModelKey, SetupStage};

    #[test]
    fn loading_and_ready_do_not_ask_to_connect_again() {
        for stage in [
            SetupStage::Loading,
            SetupStage::Ready {
                active: ModelKey {
                    connection_id: "custom".into(),
                    model_id: "chat".into(),
                },
            },
        ] {
            assert!(matches!(
                llm_setup_widget_for_stage(&stage, None),
                AgUiWidget::SurfaceCard { .. }
            ));
        }
    }

    #[test]
    fn custom_key_setup_and_runtime_errors_do_not_guess_openrouter() {
        let widget = llm_setup_widget_for_stage(
            &SetupStage::NeedsModelKey {
                model_id: "chat".into(),
                connection_id: "custom".into(),
                connection_name: "My service".into(),
            },
            None,
        );
        let description = format!("{widget:?}");
        assert!(description.contains("setup:selected-key"));
        assert!(!description.contains("openrouter"));
        let fallback = default_llm_setup_widget(Some(
            "Step 1 complete, but key is connected to a different server",
        ));
        let description = format!("{fallback:?}");
        assert!(description.contains("setup:recommended-models"));
        assert!(!description.contains("OpenRouter"));
        assert!(!description.contains("setup:openrouter-key"));
    }
}

#[cfg(test)]
mod component_storage_tests {
    use super::{ChartKind, ChartValue, MapPlace, UiComponent, layout_places, microdegrees};

    /// Chat history stores replies as JSON. Every component must round-trip, or the
    /// whole conversation fails to save.
    #[test]
    fn every_component_survives_being_saved_and_read_back() {
        let reply = UiComponent::Column(vec![
            UiComponent::Row(vec![
                UiComponent::Badge("New".into()),
                UiComponent::Code("let x = 1;".into()),
            ]),
            UiComponent::Text {
                text: "Hi".into(),
                heading: false,
            },
            UiComponent::Divider,
        ]);
        let saved = serde_json::to_string(&reply).expect("components serialize");
        let read: UiComponent = serde_json::from_str(&saved).expect("components deserialize");
        assert_eq!(read, reply);
    }

    /// Replies saved before this fix keep loading.
    #[test]
    fn components_saved_earlier_still_load() {
        let earlier = r#"{"type":"text","text":"Hi","heading":true}"#;
        assert_eq!(
            serde_json::from_str::<UiComponent>(earlier).unwrap(),
            UiComponent::Text {
                text: "Hi".into(),
                heading: true
            }
        );
    }

    /// A places map, a picture and a chart survive chat history, and a text
    /// component saved before they existed still loads.
    #[test]
    fn places_image_and_chart_round_trip_and_older_text_still_loads() {
        let reply = UiComponent::Column(vec![
            malls(),
            UiComponent::Image {
                name: "Central Phuket mall".into(),
                bytes: Some(vec![0x89, b'P', b'N', b'G', 1, 2, 3]),
            },
            UiComponent::Chart {
                title: "Shops compared".into(),
                kind: ChartKind::Bar,
                values: vec![
                    ChartValue {
                        label: "Floresta".into(),
                        value_milli: 120_000,
                    },
                    ChartValue {
                        label: "Festival".into(),
                        value_milli: 80_000,
                    },
                ],
            },
        ]);
        let saved = serde_json::to_string(&reply).expect("components serialize");
        let read: UiComponent = serde_json::from_str(&saved).expect("components deserialize");
        assert_eq!(read, reply);
        let earlier = r#"{"type":"text","text":"Hi","heading":true}"#;
        let older = serde_json::from_str::<UiComponent>(earlier).expect("older text loads");
        assert_eq!(
            older,
            UiComponent::Text {
                text: "Hi".into(),
                heading: true
            }
        );
        println!("component storage test passed");
        println!("saved={saved}");
        println!("older text still loads: {older:?}");
    }

    #[test]
    fn distinct_coordinates_land_apart_and_a_place_without_them_keeps_its_words() {
        let mut places = mall_places();
        places.push(MapPlace {
            name: "Boat Avenue".into(),
            area: "Chalong".into(),
            description: "Local souvenirs, better than the malls for gifts.".into(),
            latitude_micro: None,
            longitude_micro: None,
        });
        places.push(MapPlace {
            name: "Only a latitude".into(),
            area: "Somewhere".into(),
            description: "Not enough to plot.".into(),
            latitude_micro: Some(7_000_000),
            longitude_micro: None,
        });
        let laid = layout_places(&places);
        let central = &laid[0];
        let jungceylon = &laid[1];
        let (central_x, central_y) = (central.x.expect("central"), central.y.expect("central"));
        let (jung_x, jung_y) = (
            jungceylon.x.expect("jungceylon"),
            jungceylon.y.expect("jungceylon"),
        );
        assert!(
            (central_x - jung_x).abs() > 0.05,
            "longitudes differ, so x differs: {central_x} vs {jung_x}"
        );
        assert!(
            (central_y - jung_y).abs() > 0.05,
            "latitudes differ, so y differs: {central_y} vs {jung_y}"
        );
        // Central is farther north, and north is the top of the box.
        assert!(central_y < jung_y);
        assert!(central_x > jung_x);
        let boat = &laid[2];
        assert_eq!(boat.name, "Boat Avenue");
        assert_eq!(
            boat.description,
            "Local souvenirs, better than the malls for gifts."
        );
        assert_eq!(boat.x, None);
        assert_eq!(boat.y, None);
        assert_eq!(laid[3].name, "Only a latitude");
        assert_eq!(laid[3].description, "Not enough to plot.");
        assert_eq!(laid[3].x, None);
        println!(
            "layout test passed central=({central_x},{central_y}) jungceylon=({jung_x},{jung_y}) boat=({}, none)",
            boat.name
        );
    }

    fn malls() -> UiComponent {
        UiComponent::Places {
            places: mall_places(),
        }
    }

    fn mall_places() -> Vec<MapPlace> {
        vec![
            MapPlace {
                name: "Central Phuket".into(),
                area: "Phuket Town".into(),
                description: "Floresta and Festival, joined by a skywalk. Open 11:00–22:00.".into(),
                latitude_micro: microdegrees(7.875),
                longitude_micro: microdegrees(98.375),
            },
            MapPlace {
                name: "Jungceylon".into(),
                area: "Patong".into(),
                description:
                    "In Patong, with a food court and an evening square. Open 11:00–22:00.".into(),
                latitude_micro: microdegrees(7.75),
                longitude_micro: microdegrees(98.25),
            },
        ]
    }
}
