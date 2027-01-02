//! Chat conversation history domain: threads, recency grouping, `Chats | Scheduled`
//! filter buckets, auto-titling, pinning, renaming, and soft-deletion.
//!
//! Modeled after `SovraSRXProduction`'s `RecentConversationsRail` (`group-conversations.ts`,
//! `chat-filter-pills.tsx`, `scheduled.ts`, and `conversation-row.tsx`). Pure and
//! deterministic: no clocks or IO (callers supply timestamps when needed).

use crate::agui::{ChatMessage, MessageRole};
use crate::memory::Timestamp;

/// The two history rail buckets in `SovraSRX`: ordinary user chats vs scheduler-created runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatHistoryFilter {
    Chats,
    Scheduled,
}

impl ChatHistoryFilter {
    pub const ALL: [Self; 2] = [Self::Chats, Self::Scheduled];

    pub fn label(self) -> &'static str {
        match self {
            Self::Chats => "Chats",
            Self::Scheduled => "Scheduled",
        }
    }
}

/// Discriminates regular user-initiated conversations from headless or triggered schedule runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConversationKind {
    Chat,
    Scheduled,
}

impl ConversationKind {
    pub fn matches_filter(self, filter: ChatHistoryFilter) -> bool {
        match filter {
            ChatHistoryFilter::Chats => self == Self::Chat,
            ChatHistoryFilter::Scheduled => self == Self::Scheduled,
        }
    }
}

/// Recency buckets used to group non-pinned conversations in the history rail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecencyBucket {
    Today,
    Yesterday,
    Previous7Days,
    Previous30Days,
    Older,
}

impl RecencyBucket {
    pub const ALL: [Self; 5] = [
        Self::Today,
        Self::Yesterday,
        Self::Previous7Days,
        Self::Previous30Days,
        Self::Older,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Today => "Today",
            Self::Yesterday => "Yesterday",
            Self::Previous7Days => "Previous 7 Days",
            Self::Previous30Days => "Previous 30 Days",
            Self::Older => "Older",
        }
    }
}

const MINUTE_MS: i64 = 60_000;
const HOUR_MS: i64 = 3_600_000;
const DAY_MS: i64 = 86_400_000;

/// Classifies `updated_at` relative to `now` into a [`RecencyBucket`].
pub fn recency_bucket(updated_at: Timestamp, now: Timestamp) -> RecencyBucket {
    let age_ms = (now.millis() - updated_at.millis()).max(0);
    if age_ms < DAY_MS {
        RecencyBucket::Today
    } else if age_ms < 2 * DAY_MS {
        RecencyBucket::Yesterday
    } else if age_ms < 7 * DAY_MS {
        RecencyBucket::Previous7Days
    } else if age_ms < 30 * DAY_MS {
        RecencyBucket::Previous30Days
    } else {
        RecencyBucket::Older
    }
}

/// [`recency_bucket`] by calendar day on the person's own clock: "Today" is
/// since midnight there, not the last 24 hours, so at 9am a chat from 2pm the
/// day before is under "Yesterday".
pub fn recency_bucket_in(
    updated_at: Timestamp,
    now: Timestamp,
    zone: &crate::LocalZone,
) -> RecencyBucket {
    bucket_for_days_ago(zone.local(now).days - zone.local(updated_at).days)
}

/// The heading for something last changed `days_ago` calendar days back. A
/// change dated after "now" (a clock that moved) counts as today.
fn bucket_for_days_ago(days_ago: i64) -> RecencyBucket {
    if days_ago <= 0 {
        RecencyBucket::Today
    } else if days_ago == 1 {
        RecencyBucket::Yesterday
    } else if days_ago < 7 {
        RecencyBucket::Previous7Days
    } else if days_ago < 30 {
        RecencyBucket::Previous30Days
    } else {
        RecencyBucket::Older
    }
}

/// Formats a compact relative timestamp (`"now"`, `"5m"`, `"3h"`, `"2d"`, `"2w"`).
pub fn format_relative_time(updated_at: Timestamp, now: Timestamp) -> String {
    let diff_ms = (now.millis() - updated_at.millis()).max(0);
    if diff_ms < MINUTE_MS {
        "now".to_owned()
    } else if diff_ms < HOUR_MS {
        format!("{}m", diff_ms / MINUTE_MS)
    } else if diff_ms < DAY_MS {
        format!("{}h", diff_ms / HOUR_MS)
    } else if diff_ms < 7 * DAY_MS {
        format!("{}d", diff_ms / DAY_MS)
    } else {
        format!("{}w", (diff_ms / (7 * DAY_MS)).max(1))
    }
}

/// Default placeholder title for an untitled conversation.
pub const NEW_CHAT_TITLE: &str = "New chat";

/// Generates a concise conversation title from the first user prompt.
///
/// Strips common conversational filler prefixes ("Can you help me", "Please explain", etc.)
/// and capitalizes the first character so instant fallback titles look like clean topic headings.
pub fn derive_chat_title(prompt: &str) -> String {
    let first_line = prompt.trim().lines().next().unwrap_or_default().trim();
    if first_line.is_empty() {
        return NEW_CHAT_TITLE.to_owned();
    }
    let lower = first_line.to_lowercase();
    let mut stripped = first_line;
    for prefix in [
        "can you please ",
        "could you please ",
        "can you help me ",
        "could you help me ",
        "help me write a ",
        "help me write ",
        "help me ",
        "please explain ",
        "explain this to me simply, like i'm new to it: ",
        "explain to me ",
        "i want to know ",
        "tell me about ",
        "what is the best way to ",
    ] {
        if lower.starts_with(prefix) && first_line.len() > prefix.len() + 3 {
            stripped = first_line[prefix.len()..].trim();
            break;
        }
    }
    let cleaned = sanitize_generated_title(stripped);
    if cleaned.is_empty() {
        return NEW_CHAT_TITLE.to_owned();
    }
    let max_chars = 48;
    let char_count = cleaned.chars().count();
    if char_count <= max_chars {
        cleaned
    } else {
        let prefix: String = cleaned.chars().take(max_chars - 1).collect();
        format!("{}…", prefix.trim_end())
    }
}

/// Cleans and normalizes a raw model-generated title (strips surrounding quotes, markdown
/// bold/headers, `Title:` prefixes, and trailing punctuation, and caps length at 52 chars).
pub fn sanitize_generated_title(raw: &str) -> String {
    let line = raw
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or_default();
    let without_label = line
        .strip_prefix("Title:")
        .or_else(|| line.strip_prefix("title:"))
        .unwrap_or(line)
        .trim();
    let trimmed = without_label
        .trim_matches(|c: char| matches!(c, '"' | '\'' | '“' | '”' | '`' | '*' | '#' | '-'))
        .trim()
        .trim_end_matches(['.', '!', ';', ':'])
        .trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let mut chars = trimmed.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let mut capitalized: String = first.to_uppercase().collect();
    capitalized.extend(chars);
    let max_chars = 52;
    if capitalized.chars().count() <= max_chars {
        capitalized
    } else {
        let prefix: String = capitalized.chars().take(max_chars - 1).collect();
        format!("{}…", prefix.trim_end())
    }
}

/// Generates a single-line subtitle preview from the most recent message.
pub fn derive_message_preview(text: &str) -> String {
    let single_line: String = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let max_chars = 64;
    if single_line.chars().count() <= max_chars {
        single_line
    } else {
        let prefix: String = single_line.chars().take(max_chars - 1).collect();
        format!("{}…", prefix.trim_end())
    }
}

/// Semantic icon category derived from conversation title keywords (mirrors `conversation-icon.tsx`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConversationTopicIcon {
    Chat,
    Code,
    Market,
    Housing,
    Schedule,
    Search,
    Document,
}

/// Infers a semantic topic icon from the conversation title and kind.
pub fn infer_topic_icon(title: &str, kind: ConversationKind) -> ConversationTopicIcon {
    if kind == ConversationKind::Scheduled {
        return ConversationTopicIcon::Schedule;
    }
    let lower = title.to_lowercase();
    if [
        "schedul",
        "daily",
        "morning brief",
        "recurring",
        "cron",
        "weekly",
    ]
    .iter()
    .any(|k| lower.contains(k))
    {
        ConversationTopicIcon::Schedule
    } else if [
        "rust", "code", "bug", "refactor", "trait", "test", "api", "build", "git",
    ]
    .iter()
    .any(|k| lower.contains(k))
    {
        ConversationTopicIcon::Code
    } else if [
        "stock",
        "market",
        "fund",
        "invest",
        "portfolio",
        "ticker",
        "nasdaq",
    ]
    .iter()
    .any(|k| lower.contains(k))
    {
        ConversationTopicIcon::Market
    } else if [
        "hous",
        "property",
        "villa",
        "apartment",
        "mortgage",
        "real estate",
    ]
    .iter()
    .any(|k| lower.contains(k))
    {
        ConversationTopicIcon::Housing
    } else if ["research", "search", "find", "explore", "news", "paper"]
        .iter()
        .any(|k| lower.contains(k))
    {
        ConversationTopicIcon::Search
    } else if ["doc", "note", "knowledge", "index", "summary", "email"]
        .iter()
        .any(|k| lower.contains(k))
    {
        ConversationTopicIcon::Document
    } else {
        ConversationTopicIcon::Chat
    }
}

/// What a list of chats shows of one: everything but what was said in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatSummary {
    pub id: String,
    pub title: String,
    pub kind: ConversationKind,
    pub pinned: bool,
    pub updated_at: Timestamp,
    pub last_message_preview: String,
    /// How many messages it holds.
    pub messages: usize,
    /// [`ChatThread::is_untouched_draft`]: a list leaves it out.
    pub untouched_draft: bool,
}

impl ChatSummary {
    pub fn of(thread: &ChatThread) -> Self {
        Self {
            id: thread.id.clone(),
            title: thread.title.clone(),
            kind: thread.kind,
            pinned: thread.pinned,
            updated_at: thread.updated_at,
            last_message_preview: thread.last_message_preview.clone(),
            messages: thread.messages.len(),
            untouched_draft: thread.is_untouched_draft(),
        }
    }
}

/// A full conversation thread with its metadata and message transcript.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ChatThread {
    pub id: String,
    pub title: String,
    pub kind: ConversationKind,
    pub schedule_id: Option<String>,
    pub pinned: bool,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub last_message_preview: String,
    pub messages: Vec<ChatMessage>,
    #[serde(default)]
    pub deleted_at: Option<Timestamp>,
    /// Who answers in this chat. Missing on older saved chats, which stay ordinary.
    #[serde(default)]
    pub room: crate::teams::TeamRoom,
    /// Whose notes this chat may use. Missing on older saved chats, where nothing was chosen.
    #[serde(
        default,
        skip_serializing_if = "crate::chat_group::ChatFor::is_unchosen"
    )]
    pub chat_for: crate::chat_group::ChatFor,
}

impl ChatThread {
    /// Creates a new empty chat thread.
    pub fn new(id: impl Into<String>, created_at: Timestamp) -> Self {
        Self {
            id: id.into(),
            title: NEW_CHAT_TITLE.to_owned(),
            kind: ConversationKind::Chat,
            schedule_id: None,
            pinned: false,
            created_at,
            updated_at: created_at,
            last_message_preview: String::new(),
            messages: Vec::new(),
            deleted_at: None,
            room: crate::teams::TeamRoom::ordinary(),
            chat_for: crate::chat_group::ChatFor::Unchosen,
        }
    }

    /// Creates a new scheduled conversation thread linked to `schedule_id`.
    pub fn new_scheduled(
        id: impl Into<String>,
        schedule_id: impl Into<String>,
        schedule_name: &str,
        created_at: Timestamp,
    ) -> Self {
        Self {
            id: id.into(),
            title: schedule_name.trim().to_owned(),
            kind: ConversationKind::Scheduled,
            schedule_id: Some(schedule_id.into()),
            pinned: false,
            created_at,
            updated_at: created_at,
            last_message_preview: String::new(),
            messages: Vec::new(),
            deleted_at: None,
            room: crate::teams::TeamRoom::ordinary(),
            chat_for: crate::chat_group::ChatFor::Unchosen,
        }
    }

    /// Makes a chat that nothing was asked in the one where a task is run.
    pub(crate) fn be_of_task(&mut self, schedule_id: &str, name: String) {
        self.kind = ConversationKind::Scheduled;
        self.schedule_id = Some(schedule_id.to_owned());
        self.title = name;
    }

    /// True if this thread has not been soft-deleted.
    pub fn is_active(&self) -> bool {
        self.deleted_at.is_none()
    }

    /// True if this thread has no messages and still has the default placeholder title.
    pub fn is_untouched_draft(&self) -> bool {
        self.messages.is_empty()
            && (self.title == NEW_CHAT_TITLE || self.title.trim().is_empty())
            && self.kind == ConversationKind::Chat
            && self.room.is_ordinary()
            && self.chat_for.is_unchosen()
    }

    /// Returns true if the thread matches the active bucket (`Chats` vs `Scheduled`) and search query.
    pub fn matches(&self, filter: ChatHistoryFilter, query: &str) -> bool {
        if !self.is_active() || !self.kind.matches_filter(filter) {
            return false;
        }
        self.matches_needle(filter, &crate::text_search::Needle::new(query))
    }

    /// [`Self::matches`] with the search term prepared once for many threads.
    pub fn matches_needle(
        &self,
        filter: ChatHistoryFilter,
        needle: &crate::text_search::Needle,
    ) -> bool {
        if !self.is_active() || !self.kind.matches_filter(filter) {
            return false;
        }
        needle.is_empty()
            || needle.found_in(&self.title)
            || needle.found_in(&self.last_message_preview)
            || self.messages.iter().any(|m| needle.found_in(&m.text))
    }

    /// Older team chats saved the room's draft label as the conversation title.
    pub fn restore_legacy_team_title(&mut self) {
        if self.kind == ConversationKind::Chat
            && self.room.is_group()
            && self.title == crate::teams::TEAM_DRAFT_TITLE
            && let Some(title) = self.first_user_title()
        {
            self.title = title;
        }
    }

    /// Names a chat that has no name yet after the workflow that was run in it.
    /// Chats saved before that was done at once are named when they are read.
    pub fn name_after_its_workflow(&mut self) {
        if self.has_no_name()
            && self.first_user_title().is_none()
            && let Some(title) = self.workflow_title()
        {
            self.title = title;
        }
    }

    fn has_no_name(&self) -> bool {
        self.title == NEW_CHAT_TITLE || self.title.trim().is_empty()
    }

    /// The name of the first workflow that was run here by its name.
    fn workflow_title(&self) -> Option<String> {
        let run = self
            .messages
            .iter()
            .find_map(crate::workflow_chat::RunByName::of)?;
        Some(sanitize_generated_title(&run.title)).filter(|title| !title.is_empty())
    }

    fn first_user_title(&self) -> Option<String> {
        self.messages
            .iter()
            .find(|message| message.role == MessageRole::User && !message.text.trim().is_empty())
            .map(|message| derive_chat_title(&message.text))
    }

    /// Updates `title` (if still a placeholder, from the first message a person wrote, or else
    /// from the workflow that was run here), `last_message_preview`,
    /// and `updated_at` after a message is appended or updated.
    pub fn refresh_summary(&mut self, updated_at: Timestamp) {
        self.updated_at = updated_at;
        if self.has_no_name()
            && let Some(title) = self.first_user_title()
        {
            self.title = title;
        }
        self.name_after_its_workflow();
        if let Some(last) = self
            .messages
            .iter()
            .rev()
            .find(|m| !m.text.trim().is_empty() && !is_service_data(m))
        {
            self.last_message_preview = derive_message_preview(&last.text);
        }
    }
}

/// A connected service's own answer, written for a program: never a chat's preview.
fn is_service_data(message: &ChatMessage) -> bool {
    let text = message.text.trim();
    message
        .speaker
        .as_ref()
        .is_some_and(|speaker| speaker.member_id.starts_with("service:"))
        && text.starts_with(['{', '['])
}

/// Partitioned and recency-grouped view of visible conversation threads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupedHistory<'a> {
    pub pinned: Vec<&'a ChatThread>,
    pub groups: Vec<(RecencyBucket, Vec<&'a ChatThread>)>,
}

impl GroupedHistory<'_> {
    pub fn is_empty(&self) -> bool {
        self.pinned.is_empty() && self.groups.is_empty()
    }
}

/// Filters, sorts (newest `updated_at` first), partitions pinned threads, and buckets the rest by recency.
/// Buckets are rolling 24-hour windows; [`group_threads_in`] uses calendar days.
pub fn group_threads<'a>(
    threads: &'a [ChatThread],
    filter: ChatHistoryFilter,
    query: &str,
    now: Timestamp,
) -> GroupedHistory<'a> {
    group_by(threads, filter, query, |updated_at| {
        recency_bucket(updated_at, now)
    })
}

/// [`group_threads`] with "Today" and "Yesterday" as calendar days on the
/// person's own clock.
pub fn group_threads_in<'a>(
    threads: &'a [ChatThread],
    filter: ChatHistoryFilter,
    query: &str,
    now: Timestamp,
    zone: &crate::LocalZone,
) -> GroupedHistory<'a> {
    let today = zone.local(now).days;
    group_by(threads, filter, query, |updated_at| {
        bucket_for_days_ago(today - zone.local(updated_at).days)
    })
}

fn group_by<'a>(
    threads: &'a [ChatThread],
    filter: ChatHistoryFilter,
    query: &str,
    bucket_of: impl Fn(Timestamp) -> RecencyBucket,
) -> GroupedHistory<'a> {
    // The term is lowercased once for the whole list, not once per thread.
    let needle = crate::text_search::Needle::new(query);
    let mut matching: Vec<&'a ChatThread> = threads
        .iter()
        .filter(|t| t.matches_needle(filter, &needle))
        .collect();
    matching.sort_by(|a, b| {
        b.updated_at
            .cmp(&a.updated_at)
            .then_with(|| a.id.cmp(&b.id))
    });

    let mut pinned = Vec::new();
    // One pass: newest first means each bucket's threads arrive together and
    // the buckets arrive in heading order, except where a clock moved, so a
    // late arrival is put with its own heading.
    let mut groups: Vec<(RecencyBucket, Vec<&'a ChatThread>)> = Vec::new();
    for thread in matching {
        if thread.pinned {
            pinned.push(thread);
            continue;
        }
        let bucket = bucket_of(thread.updated_at);
        match groups.iter_mut().find(|(known, _)| *known == bucket) {
            Some((_, items)) => items.push(thread),
            None => groups.push((bucket, vec![thread])),
        }
    }
    groups.sort_by_key(|(bucket, _)| {
        RecencyBucket::ALL
            .iter()
            .position(|known| known == bucket)
            .unwrap_or(usize::MAX)
    });

    GroupedHistory { pinned, groups }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_services_raw_answer_never_becomes_the_preview() {
        use crate::agui::{ChatMessage, Speaker};
        let mut thread = ChatThread::new("t", Timestamp(1));
        thread.messages.push(ChatMessage::assistant(
            "a",
            "Here is your board.",
            "Just now",
            Vec::new(),
        ));
        let mut data = ChatMessage::assistant("b", "{\"cases\": []}", "Just now", Vec::new());
        data.speaker = Some(Speaker {
            member_id: "service:Court records".into(),
            name: "Court records".into(),
            icon: String::new(),
            role: String::new(),
        });
        thread.messages.push(data);
        thread.refresh_summary(Timestamp(2));
        assert_eq!(thread.last_message_preview, "Here is your board.");
    }

    #[test]
    fn derives_clean_title_and_preview() {
        assert_eq!(derive_chat_title("   "), NEW_CHAT_TITLE);
        assert_eq!(
            derive_chat_title("Summarize Q3 revenue and margin trends\nExtra line"),
            "Summarize Q3 revenue and margin trends"
        );
        assert_eq!(
            derive_chat_title("Can you help me write a Rust trait for async storage"),
            "Write a Rust trait for async storage"
        );
        assert_eq!(
            sanitize_generated_title("Title: \"Rust Async Trait Guide.\""),
            "Rust Async Trait Guide"
        );
        let long = "A".repeat(80);
        let title = derive_chat_title(&long);
        assert!(title.ends_with('…'));
        assert_eq!(title.chars().count(), 48);
    }

    #[test]
    fn partitions_pinned_and_groups_by_recency_and_filter() {
        let now = Timestamp(100 * DAY_MS);
        let mut t_pinned = ChatThread::new("c-pinned", Timestamp(90 * DAY_MS));
        t_pinned.title = "Pinned strategy".into();
        t_pinned.pinned = true;

        let mut t_today = ChatThread::new("c-today", now);
        t_today.title = "Today coding task".into();

        let mut t_yesterday =
            ChatThread::new("c-yesterday", Timestamp(now.millis() - DAY_MS - 1_000));
        t_yesterday.title = "Yesterday review".into();

        let mut t_sched = ChatThread::new_scheduled(
            "c-sched",
            "sched-morning-brief",
            "Executive Morning Brief",
            now,
        );
        t_sched.last_message_preview = "Priority emails summarized".into();

        let threads = vec![t_yesterday, t_pinned, t_today, t_sched];

        let chats = group_threads(&threads, ChatHistoryFilter::Chats, "", now);
        assert_eq!(chats.pinned.len(), 1);
        assert_eq!(chats.pinned[0].id, "c-pinned");
        assert_eq!(chats.groups.len(), 2);
        assert_eq!(chats.groups[0].0, RecencyBucket::Today);
        assert_eq!(chats.groups[0].1[0].id, "c-today");
        assert_eq!(chats.groups[1].0, RecencyBucket::Yesterday);
        assert_eq!(chats.groups[1].1[0].id, "c-yesterday");

        let scheduled = group_threads(&threads, ChatHistoryFilter::Scheduled, "", now);
        assert_eq!(scheduled.pinned, Vec::<&ChatThread>::new());
        assert_eq!(scheduled.groups.len(), 1);
        assert_eq!(scheduled.groups[0].1[0].id, "c-sched");

        let searched = group_threads(&threads, ChatHistoryFilter::Chats, "coding", now);
        assert_eq!(searched.pinned, Vec::<&ChatThread>::new());
        assert_eq!(searched.groups.len(), 1);
        assert_eq!(searched.groups[0].1[0].id, "c-today");
    }

    #[test]
    fn today_and_yesterday_are_calendar_days_on_the_persons_clock() {
        let utc = crate::LocalZone::utc();
        // 9am on day 10; a chat from 2pm on day 9 is 19 hours old.
        let nine_am = Timestamp(10 * DAY_MS + 9 * HOUR_MS);
        let two_pm_before = Timestamp(9 * DAY_MS + 14 * HOUR_MS);
        assert_eq!(recency_bucket(two_pm_before, nine_am), RecencyBucket::Today);
        assert_eq!(
            recency_bucket_in(two_pm_before, nine_am, &utc),
            RecencyBucket::Yesterday
        );
        assert_eq!(
            recency_bucket_in(Timestamp(10 * DAY_MS + 1), nine_am, &utc),
            RecencyBucket::Today
        );
        // The same two moments are one calendar day four hours east of UTC
        // only when both fall after that zone's midnight.
        let dubai = crate::LocalZone::fixed_offset(240);
        let late = Timestamp(10 * DAY_MS + 21 * HOUR_MS); // 01:00 on day 11 there
        let earlier = Timestamp(10 * DAY_MS + 19 * HOUR_MS); // 23:00 on day 10 there
        assert_eq!(recency_bucket_in(earlier, late, &utc), RecencyBucket::Today);
        assert_eq!(
            recency_bucket_in(earlier, late, &dubai),
            RecencyBucket::Yesterday
        );
        // A change dated after "now" (the clock moved) still counts as today.
        assert_eq!(
            recency_bucket_in(Timestamp(nine_am.0 + 3 * DAY_MS), nine_am, &utc),
            RecencyBucket::Today
        );
        for (days, bucket) in [
            (2, RecencyBucket::Previous7Days),
            (6, RecencyBucket::Previous7Days),
            (7, RecencyBucket::Previous30Days),
            (29, RecencyBucket::Previous30Days),
            (30, RecencyBucket::Older),
        ] {
            assert_eq!(
                recency_bucket_in(Timestamp(nine_am.0 - days * DAY_MS), nine_am, &utc),
                bucket,
                "{days} days ago"
            );
        }

        let mut old = ChatThread::new("c-old", two_pm_before);
        old.title = "Budget plan".into();
        let mut new = ChatThread::new("c-new", Timestamp(10 * DAY_MS + HOUR_MS));
        new.title = "Budget review".into();
        let threads = vec![old, new];
        let grouped = group_threads_in(&threads, ChatHistoryFilter::Chats, "BUDGET", nine_am, &utc);
        assert_eq!(
            grouped
                .groups
                .iter()
                .map(|(bucket, items)| (*bucket, items[0].id.as_str()))
                .collect::<Vec<_>>(),
            [
                (RecencyBucket::Today, "c-new"),
                (RecencyBucket::Yesterday, "c-old")
            ]
        );
        let needle = crate::text_search::Needle::new("review");
        assert!(threads[1].matches_needle(ChatHistoryFilter::Chats, &needle));
        assert!(!threads[0].matches_needle(ChatHistoryFilter::Chats, &needle));
    }
}

#[cfg(test)]
mod legacy_team_title_tests {
    use super::*;

    #[test]
    fn restored_team_history_uses_the_topic_for_its_old_default_title() {
        let mut thread = ChatThread::new("saved-team", Timestamp(5));
        thread.room = crate::teams::TeamRoom::all_helpers();
        thread.title = "My team".into();
        thread.restore_legacy_team_title();
        assert_eq!(thread.title, "My team");
        thread
            .messages
            .push(ChatMessage::user("prompt", "Plan a garden", "Now"));
        thread.restore_legacy_team_title();
        assert_eq!(thread.title, "Plan a garden");
        assert_eq!(thread.updated_at, Timestamp(5));

        thread.title = "Weekend project".into();
        thread.restore_legacy_team_title();
        assert_eq!(thread.title, "Weekend project");
    }
}
