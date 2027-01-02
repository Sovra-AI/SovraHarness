//! Sovra domain: pure types and logic shared by every other crate.
//!
//! No IO, no async runtime, no GUI. Everything here is deterministic and unit-tested;
//! adapters (runtime, UI, providers, storage) depend on this crate, never the reverse.

pub mod advanced_signin;
mod agent;
mod agui;
pub mod ai_tiers;
pub mod artifacts;
pub mod auth;
mod base64;
pub mod bug_reports;
mod capabilities;
pub mod chat_group;
pub mod chat_history;
pub mod chat_media;
pub mod chrome_helper;
mod citations;
pub mod code;
pub mod code_preparation;
pub mod coding;
pub mod communications;
pub mod connected_text;
pub mod connection_catalogue;
pub mod connections;
mod context_budget;
mod conversation_context;
pub mod decisions;
pub mod development;
pub mod document_reading;
pub mod file_access;
pub mod file_index;
pub mod files;
pub mod github;
pub mod google;
pub mod group;
mod knowledge;
pub mod knowledge_analysis;
pub mod knowledge_map;
pub mod knowledge_search;
pub mod map;
pub mod mcp;
pub mod media_playback;
mod memory;
pub mod microsoft;
pub mod mining;
pub mod models;
pub mod notebooklm;
pub mod notifications;
pub mod oauth;
pub mod people;
pub mod phone_install;
pub mod plugins;
pub mod pool;
pub mod project_prep;
pub mod projects;
mod protocol;
pub mod providers;
pub mod raspberry_pi;
pub mod records;
pub mod remote_control;
pub mod research;
pub mod residency;
mod routing;
pub mod routing_eval;
pub mod routing_tree;
mod schedules;
pub mod screens;
pub mod secrets;
pub mod secrets_scan;
pub mod server;
pub mod shown_words;
pub mod skills;
pub mod specialists;
mod status;
pub mod storage;
pub mod swarm;
pub mod teams;
pub mod terminal;
pub mod text_search;
mod time_zone;
pub mod tips;
mod tool_calls;
pub mod training;
pub mod updates;
pub mod vault;
pub mod voice;
mod web_search;
pub mod work;
pub mod workflow_builder;
pub mod workflow_chat;
pub mod workflow_desk;
pub mod workflow_files;
pub mod workflow_runs;
pub mod workflows;
mod workspace;

pub use agent::{AgentConfig, DEFAULT_GEMINI_MODEL, DEFAULT_SYSTEM_INSTRUCTION};
pub use agui::{
    AgUiEvent, AgUiWidget, BuildStep, BuildStepState, ChartKind, ChartValue, ChatMessage,
    ClarifyChip, LLM_SETUP_SURFACE_ID, LiveActivity, MapPlace, MessageParts, MessageRole,
    PictureKind, PlacedPlace, ResponseModel, Speaker, SubagentOutcome, UiComponent,
    default_llm_setup_widget, default_personal_ai_build_widget, latitude_micro, layout_places,
    llm_setup_widget_for_stage, longitude_micro, microdegrees, picture_kind, thousandths,
};
pub use auth::{AuthCommand, AuthEvent, AuthPhase, AuthSession, AuthState};
pub use capabilities::{
    Capability, ORCHESTRATOR_AGENT_ID, available_specialists, required_capabilities,
};
pub use chat_history::{
    ChatHistoryFilter, ChatSummary, ChatThread, ConversationKind, ConversationTopicIcon,
    GroupedHistory, NEW_CHAT_TITLE, RecencyBucket, derive_chat_title, derive_message_preview,
    format_relative_time, group_threads, infer_topic_icon, recency_bucket,
    sanitize_generated_title,
};
pub use chat_history::{group_threads_in, recency_bucket_in};
pub use citations::sources_footer;
pub use coding::{
    CODING_AGENT_ID, CODING_SKILL, CodeWorkspace, CodingRequest, SavedCode, accept_code_path,
    classify_coding_request, coding_title, is_coding_skill, is_project_folder_name,
    language_for_path, opens_code_workspace, package_code, project_folder_name,
    skill_requests_coding, starts_coding_run,
};
pub use connection_catalogue::{
    CatalogueCard, CatalogueKind, CatalogueSources, ConnectionCatalogue, KindCopy, LinkPhase,
    LinkProbe, PROBE_BOUND, ProbeReport, catalogue_from, first_screen_asks_for_secret,
    whatsapp_phase,
};
pub use connections::{
    AddressBookSnapshot, BridgedMessage, ChannelError, ChannelEvent, ChannelKind, ChannelSession,
    ChannelSink, ChannelStartOptions, ChatKind, ConnectionCommand, ConnectionEvent,
    ConnectionsState, GroupMatch, IncomingMessage, LinkedDevice, MessagingChannel, PollOutcome,
    SyncedGroup, TelegramAction, TelegramSettings, TelegramStatus, WhatsAppQrTicket,
    WhatsAppSettings, WhatsAppStatus, channel_of_session, is_whatsapp_group_id,
    is_whatsapp_session, telegram_action, telegram_session_id, whatsapp_session_id,
};
pub use context_budget::{
    ContextAllowance, ContextBudget, ContextLimitError, ContextTrim, MeasuredInput,
    media_input_units, text_input_units,
};
pub use conversation_context::{
    ContextMessage, ConversationContext, ConversationInput, MAX_CONTEXT_MESSAGES,
    MAX_CONTEXT_TEXT_BYTES, SaidBy,
};
pub use knowledge::{
    BeliefPicture, BeliefStanding, GuideKind, GuideTopic, MemoryExplanation, SearchPicture,
    StoryBeat, StoryStep, TimeNote, memory_explanation,
};
pub use memory::{
    BUILT_IN_SIMILARITY_FLOOR, BUILT_IN_SIMILARITY_GAP, BuiltInSearchHelper,
    DEFAULT_MEMORY_EXTRACTION_SLOTS, Embedding, Episode, EpisodeId, EpisodeKind, Fact, FactId,
    GroupEvidence, MAX_BUILT_IN_MODEL_BYTES, MAX_EPISODE_BYTES, MAX_GROUP_EVIDENCE_ITEMS,
    MAX_MEMORY_ATTEMPTS, MAX_MEMORY_CANDIDATES, MAX_MEMORY_CITATIONS, MAX_MEMORY_CONNECTIONS,
    MAX_MEMORY_CONTEXT_BYTES, MAX_MEMORY_CONTEXT_ITEMS, MAX_MEMORY_INPUT_BYTES,
    MAX_MEMORY_OUTPUT_BYTES, MAX_MEMORY_PAGE, MAX_MEMORY_PRIMARY_ITEMS, MAX_MEMORY_SEARCHES,
    MAX_MEMORY_SOURCE_DEPENDENCIES, MAX_MEMORY_SOURCE_ITEMS, MAX_PENDING_MEMORIES,
    MAX_PROFILE_CANDIDATES, MAX_PROFILE_ITEMS, MAX_RECALL_RESULTS, MEMORY_CHUNK_BYTES,
    MEMORY_EMBEDDING_BATCH, MEMORY_GRAPH_SQUARE, MEMORY_LEASE_MILLIS, MEMORY_RETRY_MILLIS,
    MEMORY_REVIEW_SESSION, MEMORY_SEMANTIC_CANDIDATES, MEMORY_SIMILARITY_FLOOR, MemoryAction,
    MemoryActivity, MemoryCandidate, MemoryCitationRef, MemoryCitationTarget, MemoryClaim,
    MemoryCommand, MemoryConnection, MemoryConnectionReason, MemoryContext, MemoryCorrection,
    MemoryCursor, MemoryDependencyTracker, MemoryDetail, MemoryDuplicateReport,
    MemoryEmbeddingInput, MemoryError, MemoryEvent, MemoryEvidence, MemoryExtractedChunk,
    MemoryExtraction, MemoryFactChat, MemoryGraph, MemoryGraphEdge, MemoryGraphEdgeKind,
    MemoryGraphNode, MemoryGraphNodeId, MemoryGraphRecord, MemoryInput, MemoryJob, MemoryJobState,
    MemoryListQuery, MemoryNeighborhood, MemoryNote, MemoryOverview, MemoryPage, MemoryPoint,
    MemoryPolicy, MemoryReader, MemoryReviewEvent, MemoryReviewResult, MemoryReviewState,
    MemorySameDetail, MemorySearch, MemorySearchHelper, MemorySemanticHit, MemorySemanticPhase,
    MemorySemanticSetting, MemorySemanticState, MemorySemanticStatus, MemorySourceAdmission,
    MemorySourceAttribution, MemorySourceAuthor, MemorySourceCursor, MemorySourceDependencies,
    MemorySourceEvidence, MemorySourceMessage, MemorySourceMetadata, MemorySourceOrigin,
    MemorySourcePage, MemorySourceProvenance, MemorySourceQuery, MemorySourceReceipt,
    MemorySourceRecord, MemorySourceScope, MemorySourceSummary, MemoryStatementPair, MemoryStatus,
    MemoryStore, MemorySubject, MemorySubjectPage, MemorySubjectQuery, MemoryVector, NewEpisode,
    NewFact, ProfileDetail, RRF_K, RecallQuery, RecalledFact, ReplyInputObserver,
    TeamMemoryCapture, Timestamp, attach_conversation_sources, check_memory_duplicates,
    confirm_memory_duplicate, consolidation_context, default_search_helper, fuse_hybrid,
    fuse_memory_sources, fuse_rrf, hide_memory_citation_tokens, is_about_person, is_self_label,
    layout_memory_graph, memory_chunk_end, memory_citation_refs, memory_citations, memory_graph,
    memory_graph_links, memory_neighborhood, memory_source_citations, parse_memory_candidates,
    parse_proposed_memories, rank_profile, score_related_ppr, statement_key, stored_version_link,
    validate_memory_batch, validate_memory_searches, validate_memory_vectors, without_repeats,
};
pub use people::{
    EMPTY_PEOPLE_NOTE, Handle, Lookup, NameMatch, PEOPLE_PAGE, PEOPLE_PULL_FAILED_NOTE, PeopleBook,
    Person, Reach, SyncedContact, phone_digits,
};
pub use protocol::{Command, Event};
pub use providers::{
    ModelTier, TierLadderEntry, default_tier_ladder, parse_params_billions, suggest_model_tier,
};
pub use research::{
    DEEP_RESEARCH_AGENT_ID, DEEP_RESEARCH_SKILL, DepthDecision, ParsedResearchGoal, ResearchBoard,
    ResearchCommand, ResearchCountdown, ResearchDepth, ResearchDepthAsk, ResearchDepthChoice,
    ResearchFinding, ResearchGoal, ResearchGoalKind, ResearchGoalState, ResearchHelperBadge,
    ResearchHelperMode, ResearchHelperOrigin, ResearchHelperProfile, ResearchLanes,
    ResearchLaunchConfig, ResearchPhase, ResearchPreferences, ResearchReportInput, ResearchSource,
    ResearchTeamSize, active_research_helper_pool, assemble_research_document,
    available_research_helpers, builtin_research_angles, count_finding_facts,
    decide_research_depth, finding_note, helper_profile_from_team_member, is_deep_research_skill,
    parse_research_plan, pick_helpers_for_goals, research_board_title, research_closing,
    resolve_research_depth, skill_requests_deep_research, source_domain,
};
pub use routing::{needs_current_facts, required_delegate};
pub use routing_eval::{evaluate_routing, heuristic_answers, resolve_tier_model};
pub use routing_tree::{
    BranchOp, DecisionBackend, QuestionKind, RouteEvaluation, RouteTarget, RoutingConfig,
    SelectionMode, TraceStep, TreeBranch, TreeNode, TreeNodeKind, TreeSpec, TypedAnswer,
    default_sovra_srx_tree,
};
pub use schedules::{
    ANSWERED_WITHOUT_WEB_SEARCH, AttemptOutcome, AttemptVerdict, DueFire, FailureKind,
    MADE_WHILE_WEB_SEARCH_IS_OFF, MAX_SCHEDULE_NAME_CHARS, MAX_SCHEDULE_PROMPT_CHARS,
    MAX_SCHEDULES, PendingDelivery, ResearchRequest, ResearchSend, RunOutcome, ScheduleBook,
    ScheduleCadence, ScheduleCommand, ScheduleError, ScheduleEvent, ScheduleItem, ScheduleRun,
    ScheduleStats, ScheduleStatus, ScheduleStore, ScheduledSend, TASK_NEEDS_WEB_SEARCH,
    TaskNeedsWeb, TickEffect, TimelineMark, TimelineMarkKind, TimelineRange,
    WAITING_FOR_WEB_SEARCH, WebLookups, Weekday, bind_timed_recipient, check_helper_may_resume,
    check_helper_may_start_skill, check_may_look_up, check_scheduled_skill, complete_run,
    compute_stats, compute_stats_for, create_in_book, create_research_in_book, create_send_in_book,
    default_schedules, delete_in_book, due_retries, finish_attempt, fire_prompt,
    hold_for_web_search, next_look_at, next_retry_at, next_run_after, one_fresh_feature,
    parse_cadence, pause_in_book, pin_run_text, recover_runs, research_digest, resume_in_book,
    run_now_in_book, snapshot_event, take_fresh_feature, tick, timeline_marks,
};
pub use schedules::{LaneMark, lane_marks, latest_runs};
pub use specialists::{SpecialistAgentSpec, default_sovra_srx_agents, specialist_id_for_route_key};
pub use status::RuntimeStatus;
pub use time_zone::{LocalTime, LocalZone};
pub use tool_calls::{
    TextToolCall, before_an_empty_call, empty_call_start, may_be_text_tool_call,
    parse_text_tool_call, split_loose_tool_call, split_text_tool_call, text_tool_call_start,
};
pub use vault::{
    AutoLockDuration, SharedVaultCipher, UnlockMode, VaultCipher, VaultCommand, VaultError,
    VaultEvent, VaultStatus,
};
pub use web_search::{
    EngineOutcome, MAX_FUSED_HITS, QueryOutcome, RankedSearch, SearchHit, WEB_SEARCH_AGENT_ID,
    WebPage, canonical_http_url, civil_date_from_unix_days, fuse_engine_outcomes,
    is_explicit_web_search, parse_and_rank_searxng, parse_mwmbl, parse_wikipedia,
    rank_search_outcomes, strip_html, wikipedia_article_url,
};
pub use workspace::{
    EarlierWords, MessageWaits, NavTab, Pressed, ScreenRoute, TaskChat, TourStep, UserProfile,
    WorkspaceState, window_title,
};
