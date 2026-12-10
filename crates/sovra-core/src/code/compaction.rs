//! Keeping a long Code session within the model's context, as `OpenCode` compacts
//! sessions: when the last call came within a reserve of the window (15 % of it, at
//! least 16k tokens), or the provider refused a request as too long, the
//! conversation so far is summarised in `OpenCode`'s sections and the next
//! conversation starts from that summary. The adapter runs the summary call; this
//! file holds the threshold, the prompt and the transcript it reads.

/// Share of the window kept free, as `OpenCode`.
pub const RESERVE_SHARE: f64 = 0.15;
/// Least room kept free, as `OpenCode`.
pub const RESERVE_MIN: u64 = 16_000;
/// The window assumed when a model's is unknown, as `OpenCode`.
pub const UNKNOWN_WINDOW: u64 = 200_000;
/// Tool output kept per call in the transcript that is summarised.
pub const TRANSCRIPT_CLIP: usize = 2_000;
/// Longest transcript handed to the summary call; older text is cut first.
pub const MAX_TRANSCRIPT_CHARS: usize = 400_000;
/// The note shown in the conversation after compacting.
pub const COMPACTED_NOTICE: &str = "Older messages were summarised to save space.";

/// The room kept free below `window`.
pub fn reserve(window: u64) -> u64 {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "context windows are far inside f64's exact integer range"
    )]
    let share = (window as f64 * RESERVE_SHARE) as u64;
    share.max(RESERVE_MIN)
}

/// Whether a call that used `used` tokens (prompt and reply) leaves too little room.
pub fn needs_compaction(used: u64, window: Option<u64>) -> bool {
    needs_compaction_with(used, window, CompactionSettings::default())
}

/// `OpenCode`'s `compaction` settings: `auto` switches automatic compaction off,
/// `buffer` sets the room kept free (a share of the window or a token count).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CompactionSettings {
    pub auto: Option<bool>,
    pub buffer: Option<Buffer>,
    /// Recent conversation kept word for word through a summary, in tokens.
    pub keep_tokens: Option<u64>,
}

/// Room kept free below the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Buffer {
    /// Hundredths of a percent of the window (`"12.5%"` is 1250).
    Share(u32),
    Tokens(u64),
}

impl Buffer {
    /// `"20%"` (1 % up to, not including, 100 %) or a whole token count.
    pub fn parse(value: &serde_json::Value) -> Result<Self, String> {
        match value {
            serde_json::Value::Number(number) => {
                number.as_u64().map(Self::Tokens).ok_or_else(|| {
                    "compaction.buffer must be a whole number of tokens or a share like \"20%\"."
                        .to_owned()
                })
            }
            serde_json::Value::String(text) => {
                let invalid = || {
                    format!("compaction.buffer {text:?} must be a share from \"1%\" to \"99%\".")
                };
                let number = text.strip_suffix('%').ok_or_else(invalid)?;
                let (whole, fraction) = number.split_once('.').unwrap_or((number, ""));
                let ok = !whole.is_empty()
                    && whole.len() <= 2
                    && !whole.starts_with('0')
                    && whole.bytes().all(|b| b.is_ascii_digit())
                    && fraction.bytes().all(|b| b.is_ascii_digit())
                    && number.contains('.') != fraction.is_empty();
                if !ok {
                    return Err(invalid());
                }
                let whole: u32 = whole.parse().map_err(|_| invalid())?;
                let hundredths: u32 = format!("{fraction:0<2}")[..2]
                    .parse()
                    .map_err(|_| invalid())?;
                Ok(Self::Share(whole * 100 + hundredths))
            }
            _ => Err(
                "compaction.buffer must be a whole number of tokens or a share like \"20%\"."
                    .to_owned(),
            ),
        }
    }

    fn room(self, window: u64) -> u64 {
        match self {
            Self::Share(hundredths) => window.saturating_mul(u64::from(hundredths)) / 10_000,
            Self::Tokens(tokens) => tokens,
        }
    }
}

/// [`needs_compaction`] under a project's settings.
pub fn needs_compaction_with(used: u64, window: Option<u64>, settings: CompactionSettings) -> bool {
    if settings.auto == Some(false) {
        return false;
    }
    let window = window
        .filter(|window| *window > 0)
        .unwrap_or(UNKNOWN_WINDOW);
    let room = settings
        .buffer
        .map_or_else(|| reserve(window), |buffer| buffer.room(window));
    used.saturating_add(room) >= window
}

/// Whether a provider's error says the request was too long for the model.
pub fn is_context_overflow(message: &str) -> bool {
    let message = message.to_ascii_lowercase();
    [
        "context_length_exceeded",
        "context length",
        "maximum context",
        "context window",
        "prompt is too long",
        "too many tokens",
        "input is too long",
        "reduce the length",
    ]
    .iter()
    .any(|sign| message.contains(sign))
}

const SUMMARY_TEMPLATE: &str = "You MUST use this format for your response (you may omit sections that aren't applicable). Do not include the <template> tags in your response.
<template>
## Objective
- [one or two brief sentences describing what the user is trying to accomplish]

## Requirements
- [constraints, preferences, requirements, and scope boundaries stated by the user, or \"(none)\"]

## Decisions
- [decisions already made and why, or \"(none)\"]

## Work State
Break the objective into smaller goals and report which are completed, which are being worked on, and which are blocked.
### Completed
- [goals that have been completed; otherwise \"(none)\"]

### Active
- [goals currently being worked on; otherwise \"(none)\"]

### Blocked
- [anything blocking progress, and why; otherwise \"(none)\"]

## Next Move
1. [ordered list of next actions, or \"(none)\"]

## Relevant Files
List the files and directories, other than the current working directory, that another agent would need to open to continue this work. Include at most 15, most important first. Do not list every file that was read or changed. Include paths outside the current working directory when relevant. If none, write \"(none)\".
- `[file or directory path]`: [brief reason it matters]

## Important Context
- [facts the next agent cannot continue without and cannot easily find on its own; or \"(none)\"]
</template>";

const SUMMARY_RULES: &str = "Rules:
- Keep each section concise. Use terse, single-line bullets, not prose paragraphs or nested lists.
- Prefer short references over detailed restatement. It is fine to leave out information the next agent can recover from the code or the files listed above.
- Preserve exact file paths, symbols, commands, error strings, URLs, and identifiers.
- Carry forward only user questions or requests that remain unanswered or require further action. Do not repeat ones that newer history has answered or resolved. Preserve exact wording when carrying one forward.
- Preserve consequential workflow state, including whether changes are uncommitted, committed, pushed, under review, or merged.
- Do not mention the summary process or that context was compacted.";

/// The instruction for the summary call, as `OpenCode`'s `buildPrompt`: a first
/// summary, or (`update`) a consolidation of an earlier summary with newer history.
pub fn summary_instruction(update: bool) -> String {
    let shared = [
        "Summarize only what the user and the assistant said and did. Leave out instructions and setup the assistant was given rather than told by the user: repository conventions, instruction files such as AGENTS.md, and environment details like the session ID. The next agent receives current versions of all of these separately.",
        SUMMARY_TEMPLATE,
        SUMMARY_RULES,
        "Do not continue the task or call tools.",
        "Return only the structured summary in the requested format. Do not include a preamble, explanation, or other commentary.",
    ];
    let lead: &[&str] = if update {
        &[
            "Update the existing checkpoint in the conversation above into one consolidated summary.",
            "Newer history always takes precedence over the existing checkpoint. Preserve previous information unless newer history clearly contradicts, supersedes, resolves, or makes it stale. If something is no longer relevant to continuing the work, you may remove it.",
            "Incorporate newer requirements, decisions, progress, and context. Reconcile Work State and Next Move: move completed work out of Active, remove resolved blockers and answered questions, and preserve unresolved or pending work.",
            "Return only the updated Markdown sections. Do not reproduce the `<conversation-checkpoint>`, `<summary>`, or `<recent-context>` wrapper tags from the previous checkpoint.",
        ]
    } else {
        &[
            "You MUST summarize the conversation above into a structured summary that will be given to another agent to resume the work.",
        ]
    };
    lead.iter()
        .chain(shared.iter())
        .copied()
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// One step of the conversation, as the summary call reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Turn {
    User(String),
    Assistant(String),
    ToolCall { name: String, arguments: String },
    ToolResult { name: String, output: String },
}

/// The newest steps that fit in `keep_tokens` (about four characters a token), word
/// for word, as `OpenCode` keeps `keep.tokens` of recent context through a summary.
/// `None` when nothing fits or nothing is asked for.
pub fn recent_context(turns: &[Turn], keep_tokens: u64) -> Option<String> {
    let budget = usize::try_from(keep_tokens.saturating_mul(4)).unwrap_or(usize::MAX);
    let mut kept: Vec<String> = Vec::new();
    let mut used = 0usize;
    for turn in turns.iter().rev() {
        let line = match turn {
            Turn::User(text) => format!("User: {text}"),
            Turn::Assistant(text) => format!("Assistant: {text}"),
            Turn::ToolCall { name, arguments } => format!("Tool call {name}: {arguments}"),
            Turn::ToolResult { name, output } => format!("Tool result {name}: {output}"),
        };
        let size = line.chars().count();
        if used + size > budget {
            break;
        }
        used += size;
        kept.push(line);
    }
    if kept.is_empty() {
        return None;
    }
    kept.reverse();
    Some(format!(
        "<recent-context>\n{}\n</recent-context>",
        kept.join("\n\n")
    ))
}

/// The conversation as text for the summary call: an earlier summary first (when
/// there is one), then each step, tool output clipped to [`TRANSCRIPT_CLIP`], the
/// oldest text dropped first beyond [`MAX_TRANSCRIPT_CHARS`].
pub fn transcript(previous: Option<&str>, turns: &[Turn]) -> String {
    let clip = |text: &str| -> String {
        if text.chars().count() <= TRANSCRIPT_CLIP {
            text.to_owned()
        } else {
            let head: String = text.chars().take(TRANSCRIPT_CLIP).collect();
            format!("{head}… (cut)")
        }
    };
    let steps: Vec<String> = turns
        .iter()
        .map(|turn| match turn {
            Turn::User(text) => format!("User: {}", clip_message(text)),
            Turn::Assistant(text) => format!("Assistant: {}", clip_message(text)),
            Turn::ToolCall { name, arguments } => format!("Tool call {name}: {}", clip(arguments)),
            Turn::ToolResult { name, output } => format!("Tool result {name}: {}", clip(output)),
        })
        .collect();
    // Keep the newest steps that fit, always at least the last one.
    let mut total = 0_usize;
    let mut first = steps.len();
    while first > 0 {
        let size = steps[first - 1].chars().count() + 2;
        if total + size > MAX_TRANSCRIPT_CHARS && first < steps.len() {
            break;
        }
        total += size;
        first -= 1;
    }
    let body = steps[first..].join("\n\n");
    match previous {
        Some(summary) => format!(
            "<conversation-checkpoint>\n{}\n</conversation-checkpoint>\n\n<recent-context>\n{body}\n</recent-context>",
            summary.trim()
        ),
        None => body,
    }
}

/// Most characters of one message the summary call reads. A pasted log can be
/// larger than the whole transcript budget; its start and end say what it was.
const MAX_MESSAGE_CHARS: usize = MAX_TRANSCRIPT_CHARS / 4;

/// A message within [`MAX_MESSAGE_CHARS`]: the start and the end of a longer one,
/// with a note of how much was left out between them.
fn clip_message(text: &str) -> std::borrow::Cow<'_, str> {
    let half = MAX_MESSAGE_CHARS / 2;
    let Some((head_end, _)) = text.char_indices().nth(half) else {
        return text.into();
    };
    let Some((tail_start, _)) = text.char_indices().rev().nth(half - 1) else {
        return text.into();
    };
    if tail_start <= head_end {
        return text.into();
    }
    let left_out = text[head_end..tail_start].chars().count();
    format!(
        "{}\n[… {left_out} characters left out …]\n{}",
        &text[..head_end],
        &text[tail_start..]
    )
    .into()
}

/// What the next conversation starts from, added to the helper's instruction.
pub fn resume_section(summary: &str) -> String {
    format!(
        "Earlier in this session (older messages were summarised to save space):\n\n{}",
        summary.trim()
    )
}

/// Whether a summary reply used the template, so an empty or chatty reply isn't
/// kept as the checkpoint.
pub fn looks_like_summary(reply: &str) -> bool {
    reply.contains("## Objective")
        || reply.contains("## Work State")
        || reply.contains("## Next Move")
}

#[cfg(test)]
mod settings_tests {
    use super::{Buffer, CompactionSettings, needs_compaction, needs_compaction_with};
    use serde_json::json;

    #[test]
    fn settings_move_or_switch_off_the_threshold() {
        let window = Some(100_000);
        // Default: 16k reserve on a 100k window.
        assert!(!needs_compaction(83_000, window));
        assert!(needs_compaction(84_000, window));
        let off = CompactionSettings {
            auto: Some(false),
            ..CompactionSettings::default()
        };
        assert!(!needs_compaction_with(99_999, window, off));
        let share = CompactionSettings {
            buffer: Some(Buffer::Share(4000)),
            ..CompactionSettings::default()
        };
        assert!(needs_compaction_with(60_000, window, share));
        assert!(!needs_compaction_with(59_999, window, share));
        let tokens = CompactionSettings {
            buffer: Some(Buffer::Tokens(5_000)),
            ..CompactionSettings::default()
        };
        assert!(!needs_compaction_with(94_999, window, tokens));
        assert!(needs_compaction_with(95_000, window, tokens));
    }

    #[test]
    fn recent_context_keeps_the_newest_steps_that_fit() {
        use super::{Turn, recent_context};
        let turns = [
            Turn::User("old request".into()),
            Turn::Assistant("x".repeat(400)),
            Turn::User("latest request".into()),
            Turn::Assistant("done".into()),
        ];
        let kept = recent_context(&turns, 10).expect("fits");
        assert!(kept.contains("User: latest request\n\nAssistant: done"));
        assert!(!kept.contains("old request"));
        assert!(kept.starts_with("<recent-context>"));
        assert_eq!(recent_context(&turns, 0), None);
        assert!(recent_context(&turns, 1_000).is_some_and(|text| text.contains("old request")));
    }

    #[test]
    fn buffers_parse_like_opencode() {
        assert_eq!(Buffer::parse(&json!("20%")), Ok(Buffer::Share(2000)));
        assert_eq!(Buffer::parse(&json!("12.5%")), Ok(Buffer::Share(1250)));
        assert_eq!(Buffer::parse(&json!("1%")), Ok(Buffer::Share(100)));
        assert_eq!(Buffer::parse(&json!(8000)), Ok(Buffer::Tokens(8000)));
        for bad in [
            json!("100%"),
            json!("0%"),
            json!("5"),
            json!("05%"),
            json!("1.%"),
            json!(-1),
            json!(true),
        ] {
            assert!(Buffer::parse(&bad).is_err(), "{bad}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        RESERVE_MIN, Turn, is_context_overflow, looks_like_summary, needs_compaction, reserve,
        resume_section, summary_instruction, transcript,
    };

    #[test]
    fn the_reserve_is_fifteen_percent_or_sixteen_thousand() {
        assert_eq!(reserve(200_000), 30_000);
        assert_eq!(reserve(32_000), RESERVE_MIN);
        assert!(needs_compaction(170_000, Some(200_000)));
        assert!(!needs_compaction(169_999, Some(200_000)));
        assert!(needs_compaction(16_000, Some(32_000)));
        assert!(
            !needs_compaction(100_000, None),
            "unknown windows count as 200k"
        );
        assert!(needs_compaction(170_000, Some(0)));
    }

    #[test]
    fn overflow_errors_are_recognised() {
        assert!(is_context_overflow(
            "This model's maximum context length is 8192 tokens"
        ));
        assert!(is_context_overflow("error code: context_length_exceeded"));
        assert!(is_context_overflow(
            "prompt is too long: 210000 tokens > 200000 maximum"
        ));
        assert!(!is_context_overflow("rate limited"));
    }

    #[test]
    fn the_instruction_follows_opencode_for_first_and_updated_summaries() {
        let first = summary_instruction(false);
        assert!(first.starts_with("You MUST summarize the conversation above"));
        assert!(first.contains("## Objective") && first.contains("## Relevant Files"));
        assert!(first.ends_with("Do not include a preamble, explanation, or other commentary."));
        let update = summary_instruction(true);
        assert!(update.starts_with("Update the existing checkpoint"));
        assert!(update.contains("Newer history always takes precedence"));
    }

    #[test]
    fn the_transcript_clips_tool_output_and_wraps_an_earlier_summary() {
        let turns = vec![
            Turn::User("Fix the build".into()),
            Turn::ToolCall {
                name: "run_command".into(),
                arguments: "{\"command\":\"cargo build\"}".into(),
            },
            Turn::ToolResult {
                name: "run_command".into(),
                output: "e".repeat(5_000),
            },
            Turn::Assistant("Fixed src/lib.rs:12".into()),
        ];
        let text = transcript(None, &turns);
        assert!(text.starts_with("User: Fix the build\n\nTool call run_command: {\"command\""));
        assert!(text.contains("… (cut)"));
        assert!(text.ends_with("Assistant: Fixed src/lib.rs:12"));
        assert!(text.len() < 3_000);
        let updated = transcript(Some("## Objective\n- Fix the build"), &turns[..1]);
        assert!(updated.starts_with("<conversation-checkpoint>\n## Objective"));
        assert!(updated.ends_with("User: Fix the build\n</recent-context>"));
        assert!(resume_section("## Objective\n- x").contains("summarised to save space"));
        assert!(looks_like_summary("## Objective\n- x"));
        assert!(!looks_like_summary("Sure, here you go!"));
    }

    #[test]
    fn one_huge_message_and_a_long_session_stay_within_the_budget() {
        use super::MAX_TRANSCRIPT_CHARS;
        let pasted = format!("START {} END", "log line é\n".repeat(100_000));
        let text = transcript(None, &[Turn::User(pasted.clone())]);
        assert!(
            text.chars().count() <= MAX_TRANSCRIPT_CHARS,
            "{}",
            text.len()
        );
        assert!(text.starts_with("User: START log line"));
        assert!(text.ends_with(" END"));
        assert!(text.contains("characters left out …]"));
        let text = transcript(None, &[Turn::Assistant(pasted)]);
        assert!(text.chars().count() <= MAX_TRANSCRIPT_CHARS);
        // A short message is untouched.
        assert_eq!(transcript(None, &[Turn::User("hi".into())]), "User: hi");

        // Thousands of steps: the newest that fit are kept, in order.
        let turns: Vec<Turn> = (0..50_000)
            .map(|index| Turn::User(format!("message number {index}")))
            .collect();
        let text = transcript(None, &turns);
        assert!(text.chars().count() <= MAX_TRANSCRIPT_CHARS);
        assert!(text.ends_with("User: message number 49999"));
        assert!(!text.contains("User: message number 0\n"));
        let kept = text.matches("User: ").count();
        assert!(kept > 100 && kept < 50_000, "{kept}");
        let first: usize = text["User: message number ".len()..]
            .split('\n')
            .next()
            .unwrap()
            .parse()
            .unwrap();
        assert_eq!(first + kept, 50_000, "a suffix, nothing skipped");
    }
}
