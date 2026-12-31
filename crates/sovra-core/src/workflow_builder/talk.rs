//! Which messages of a chat are there to plan a workflow.
//!
//! On such a turn the helper has the workflow tools and no others
//! ([`super::TurnFacts::only_workflows`]). A person asks for a workflow once,
//! and the helper may ask something back. The answer, such as "the one on my
//! desktop", says nothing about workflows by itself: what it is there for is
//! read from the chat before it.
//!
//! It is read from the chat as it is saved, and nothing is kept beside that.
//! So it also holds when Sovra was closed between the question and the answer.

use super::{ASK_AGAIN, CHANGE_THE_PLAN, PlanCard, PlanStanding, regular};
use crate::projects::asks_for_a_routine;
use crate::skills::{leading_shortcut, research_words};
use crate::workflow_chat::is_workflow_line;
use crate::workspace::before_note;
use crate::{AgUiWidget, ChatMessage, MessageRole};

/// The names of **Automate a task**, the skill that asks for a workflow.
const SHORTCUTS: [&str; 3] = ["workflows", "workflow", "automate"];
/// How much of what the person wrote on the way to a plan is given back.
const MAX_SAID_CHARS: usize = 4_000;

const NO_PLAN: &str = "Note: No plan was made yet. Say more about what the workflow should do, \
                       or start a new chat for something else.";
const NOT_MADE: &str = "Note: No workflow was made yet. Say more about what it should do, or start \
                        a new chat for something else.";
const NO_CHANGE: &str = "Note: The plan was not changed. Say more about what should be \
                         different, or start a new chat for something else.";

/// What Sovra answers when the person types yes to a plan that waits.
pub const PRESS_BUILD_IT: &str = "Press Build it on the plan to start.";

/// Words that agree. One of them has to be there.
const AGREES: [&str; 22] = [
    "yes",
    "yeah",
    "yep",
    "yup",
    "ok",
    "okay",
    "sure",
    "go",
    "do",
    "build",
    "start",
    "make",
    "create",
    "proceed",
    "continue",
    "approve",
    "approved",
    "agreed",
    "confirm",
    "confirmed",
    "good",
    "right",
];
/// Words that may stand beside them without saying anything else.
const BESIDE_A_YES: [&str; 33] = [
    "please", "ahead", "it", "that", "this", "the", "plan", "workflow", "now", "for", "me", "then",
    "and", "with", "on", "thanks", "thank", "you", "great", "perfect", "fine", "looks", "sounds",
    "is", "all", "i", "am", "im", "thats", "its", "lets", "just", "so",
];
/// A longer message says something the helper has to read.
const MAX_YES_WORDS: usize = 8;

/// Whether the whole of `message` is a plain yes, such as "yes, build it" or
/// "go ahead". Anything more, a question or a "but", is for the helper.
pub fn agrees(message: &str) -> bool {
    let plain = message
        .trim()
        .to_lowercase()
        .replace(['\u{2019}', '\''], "");
    if plain.contains(['?', '/', '\n']) || plain.chars().any(|letter| letter.is_ascii_digit()) {
        return false;
    }
    let words: Vec<&str> = plain
        .split(|letter: char| !letter.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    (1..=MAX_YES_WORDS).contains(&words.len())
        && words.iter().any(|word| AGREES.contains(word))
        && words
            .iter()
            .all(|word| AGREES.contains(word) || BESIDE_A_YES.contains(word))
}

/// What a turn that plans a workflow is to end with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanAsk {
    /// A plan.
    New,
    /// Another version of the plan that is on a card.
    Changed,
}

/// What a chat is still to have a plan for: its last turn was there to plan a
/// workflow, and ended with neither a plan nor a build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenAsk {
    pub ask: PlanAsk,
    /// What the person wrote since they asked, that message included.
    pub said: String,
}

/// What one message of the person is, by itself.
enum Message {
    AsksFor(PlanAsk),
    /// Any other shortcut, and words that call a skill as one does.
    CallsASkill,
    Words,
}

impl Message {
    fn of(text: &str) -> Self {
        if let Some((name, words)) = leading_shortcut(text) {
            let ours = SHORTCUTS.iter().any(|own| own.eq_ignore_ascii_case(name));
            return if ours && !words.is_empty() {
                Self::AsksFor(PlanAsk::New)
            } else {
                Self::CallsASkill
            };
        }
        if research_words(text).is_some() {
            return Self::CallsASkill;
        }
        let change = CHANGE_THE_PLAN.trim_end();
        let begins = text.trim_start().get(..change.len());
        if begins.is_some_and(|begins| begins.eq_ignore_ascii_case(change)) {
            Self::AsksFor(PlanAsk::Changed)
        } else if text.contains(ASK_AGAIN) {
            Self::AsksFor(PlanAsk::New)
        } else {
            Self::Words
        }
    }
}

/// What `message` asks the helper to plan, or `None` for an ordinary message.
/// `open` is what the chat before it is still to have a plan for.
///
/// Words that only sound like a workflow are an ordinary message.
pub fn asks_for_a_plan(message: &str, open: Option<PlanAsk>) -> Option<PlanAsk> {
    match Message::of(message) {
        Message::AsksFor(ask) => Some(ask),
        Message::CallsASkill => None,
        Message::Words => open,
    }
}

/// What the person asks to have made in `message`, in their own words, `open` being what the
/// chat before it is still to have. `None` when it asks for no new workflow, and when they
/// want to see a plan of it first.
pub fn asks_to_make(message: &str, open: Option<&OpenAsk>) -> Option<String> {
    let words = |text: &str| {
        let ours = leading_shortcut(text).map(|(_, words)| words);
        ours.unwrap_or(text).trim().to_owned()
    };
    let request = match (Message::of(message), open) {
        (Message::AsksFor(PlanAsk::New), _) => words(message),
        (Message::Words, Some(open)) if open.ask == PlanAsk::New => {
            format!("{}\n{}", words(&open.said), message.trim())
        }
        (Message::Words, None) if asks_in_plain_words(message) => words(message),
        (Message::AsksFor(PlanAsk::Changed) | Message::CallsASkill | Message::Words, _) => {
            return None;
        }
    };
    (!request.contains(ASK_AGAIN)).then_some(request)
}

/// The part of `message` that the person wrote themselves, as far as it can be told: up to
/// an empty line, a piece of code or a line that quotes somebody. What was copied from a
/// page, a file or an email comes after one, and nothing in it asks for a workflow.
pub(super) fn typed(message: &str) -> &str {
    let is_not_theirs = |line: &str| {
        let line = line.trim();
        line.is_empty() || line.starts_with("```") || line.starts_with('>')
    };
    let message = message.trim();
    let end = message
        .split_inclusive('\n')
        .scan(0, |at, line| {
            let start = *at;
            *at += line.len();
            Some((start, line))
        })
        .find(|(_, line)| is_not_theirs(line));
    end.map_or(message, |(start, _)| message[..start].trim_end())
}

/// Whether `message` is only words: it calls no skill by its shortcut, and does not
/// ask for a plan. Beside the mark that says which workflow a message is about,
/// such a message is about that workflow.
pub fn is_only_words(message: &str) -> bool {
    matches!(Message::of(message), Message::Words)
}

/// Whether `message` sounds as if something is to be done every time, so that the helper is
/// likely to plan a workflow for it although it was not asked for one.
pub fn sounds_like_every_time(message: &str) -> bool {
    const OFTEN: [&str; 14] = [
        "every",
        "everyday",
        "each",
        "whenever",
        "always",
        "daily",
        "weekly",
        "monthly",
        "hourly",
        "nightly",
        "automatic",
        "automatically",
        "regularly",
        "workflow",
    ];
    is_only_words(message)
        && message
            .to_lowercase()
            .split(|letter: char| !letter.is_alphanumeric())
            .any(|word| OFTEN.contains(&word))
}

/// Whether `message` asks for a workflow in plain words, so that a plan is what is wanted
/// and nothing is left to the helper's choice: "Every Monday at nine, count the files in my
/// Invoices folder", or "make me a workflow that tidies my downloads".
///
/// A small AI that could choose offered to change another workflow instead. This is certain
/// where the words say all three: when, an order, and files, which is what a workflow
/// always can work with. It is where something comes back that a workflow does by itself
/// too ([`regular`]). Anything else for every day may be for the web or another person, and
/// is an ordinary message.
pub fn asks_in_plain_words(message: &str) -> bool {
    kind_and_asks(message).1
}

/// What `message` is, and whether it [`asks_in_plain_words`].
fn kind_and_asks(message: &str) -> (Message, bool) {
    let kind = Message::of(message);
    let asks = matches!(kind, Message::Words) && words_ask_for_one(message);
    (kind, asks)
}

fn words_ask_for_one(message: &str) -> bool {
    let lower = typed(message).to_lowercase();
    let words: Vec<&str> = lower
        .split(|letter: char| !letter.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    if regular::is_for_a_workflow(&words) {
        return true;
    }
    if !asks_for_a_routine(&lower, &words) || words.iter().any(|word| ELSEWHERE.contains(word)) {
        return false;
    }
    let mut to_do = words
        .iter()
        .skip_while(|word| POLITE.contains(word))
        .peekable();
    // "Make me a workflow that …"
    if to_do.next_if(|word| MAKES.contains(word)).is_some() {
        let mut named = to_do.clone().take(NEAR_THE_ORDER);
        return named.any(|word| *word == "workflow");
    }
    let order = to_do.find(|word| !says_when(word));
    order.is_some_and(|word| ORDERS.contains(word)) && words.iter().any(|word| FILES.contains(word))
}

/// Whether `message` asks for a workflow in words that do not name one: "every day at 9
/// remind me to drink water". What the person wants is that it happens. Where a workflow
/// cannot do it, something else may.
pub fn wants_it_done_in_any_way(message: &str) -> bool {
    asks_in_plain_words(message) && !names_a_workflow(typed(message))
}

pub(super) fn names_a_workflow(words: &str) -> bool {
    words
        .split(|letter: char| !letter.is_alphanumeric())
        .any(|word| ["workflow", "workflows"].contains(&&*word.to_lowercase()))
}

/// Whether `word` can stand in "every second Monday at half past nine".
pub(super) fn says_when(word: &str) -> bool {
    word.starts_with(|letter: char| letter.is_ascii_digit()) || WHEN.contains(&word)
}

pub(super) const POLITE: [&str; 16] = [
    "please", "can", "could", "will", "would", "you", "i", "id", "d", "want", "need", "like", "to",
    "hi", "hey", "sovra",
];
const MAKES: [&str; 4] = ["make", "create", "build", "set"];
/// "a", "me a new" and "up a simple" may come before "workflow".
const NEAR_THE_ORDER: usize = 5;
const FILES: [&str; 8] = [
    "file",
    "files",
    "folder",
    "folders",
    "pdf",
    "pdfs",
    "document",
    "documents",
];
const ORDERS: [&str; 24] = [
    "ask",
    "back",
    "check",
    "clean",
    "copy",
    "count",
    "find",
    "give",
    "go",
    "let",
    "list",
    "look",
    "move",
    "notify",
    "put",
    "read",
    "rename",
    "save",
    "show",
    "sort",
    "summarise",
    "summarize",
    "take",
    "tell",
];
/// What no workflow reaches by itself, but for an app that is connected.
pub(super) const ELSEWHERE: [&str; 9] = [
    "web", "website", "internet", "online", "email", "emails", "mail", "news", "weather",
];
const WHEN: [&str; 62] = [
    "every",
    "each",
    "whenever",
    "automate",
    "other",
    "second",
    "third",
    "single",
    "first",
    "last",
    "minute",
    "minutes",
    "hour",
    "hours",
    "day",
    "days",
    "morning",
    "afternoon",
    "evening",
    "night",
    "week",
    "weeks",
    "weekday",
    "weekdays",
    "month",
    "months",
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
    "at",
    "in",
    "the",
    "on",
    "of",
    "and",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirty",
    "half",
    "quarter",
    "past",
    "am",
    "pm",
    "o",
    "clock",
    "noon",
    "midnight",
    "please",
];

/// What `chat` is still to have a plan for. `chat` ends before the message that
/// is about to be answered.
///
/// It is over once there is a plan or a build, once the person called another
/// skill or spoke with somebody else, and, for a change, once they answered the
/// plan it was about.
pub fn still_planning(chat: &[ChatMessage]) -> Option<OpenAsk> {
    still_planning_by(chat, kind_and_asks)
}

/// `read` is asked once about each message on the way back. In a long chat with no word of a
/// workflow that is all of them, and to read one is nearly all this costs.
fn still_planning_by(
    chat: &[ChatMessage],
    mut read: impl FnMut(&str) -> (Message, bool),
) -> Option<OpenAsk> {
    let mut said = Vec::new();
    let mut end = chat.len();
    while let Some(at) = chat[..end]
        .iter()
        .rposition(|message| message.role == MessageRole::User)
    {
        if chat[at + 1..end].iter().any(settles_it) {
            return None;
        }
        let message = &chat[at];
        let (kind, asks) = read(&message.text);
        // The answer was something else than a workflow, and it ended there.
        if asks
            && !names_a_workflow(typed(&message.text))
            && !chat[at + 1..end].iter().any(is_a_question)
        {
            return None;
        }
        said.push(message.text.as_str());
        let kind = if asks {
            Message::AsksFor(PlanAsk::New)
        } else {
            kind
        };
        match kind {
            Message::CallsASkill => return None,
            Message::Words => end = at,
            Message::AsksFor(ask) => {
                let over = match ask {
                    PlanAsk::New => false,
                    PlanAsk::Changed => latest_plan(&chat[..at]).is_some_and(is_answered),
                };
                said.reverse();
                return (!over).then(|| OpenAsk {
                    ask,
                    said: said.join("\n").chars().take(MAX_SAID_CHARS).collect(),
                });
            }
        }
    }
    None
}

/// What the person wrote last in `chat`, when the helper's reply to it offers to make a
/// workflow: "Shall I make a workflow for that?". A plain yes ([`agrees`]) then asks for one.
/// Only their own words are given back. What the helper wrote may come from anywhere.
pub fn offered(chat: &[ChatMessage]) -> Option<String> {
    const MAKES_ONE: [&str; 5] = ["make", "build", "create", "set up", "turn"];
    let at = chat
        .iter()
        .rposition(|message| message.role == MessageRole::User)?;
    let reply = &chat[at + 1..];
    if reply.iter().any(settles_it) || !is_only_words(&chat[at].text) {
        return None;
    }
    let is_an_offer = |sentence: &str| {
        let lower = sentence.to_lowercase();
        let makes = MAKES_ONE.iter().filter_map(|word| lower.find(word)).min();
        // "Shall I delete the workflow that makes …" offers none.
        let workflow = lower.find("workflow").zip(makes);
        asks_something(sentence) && workflow.is_some_and(|(workflow, makes)| makes < workflow)
    };
    reply
        .iter()
        .filter(|line| !is_workflow_line(line))
        .any(|line| {
            // Do not split inside addresses or filenames like `me@example.com?`.
            let mut start = 0;
            let text = line.text.as_str();
            let mut chars = text.char_indices().peekable();
            while let Some((at, ch)) = chars.next() {
                let ends_sentence = matches!(ch, '!' | '?' | '？' | '؟' | '\n')
                    || (ch == '.' && chars.peek().is_none_or(|(_, next)| next.is_whitespace()));
                if ends_sentence {
                    let end = at + ch.len_utf8();
                    if is_an_offer(&text[start..end]) {
                        return true;
                    }
                    start = end;
                }
            }
            start < text.len() && is_an_offer(&text[start..])
        })
        .then(|| typed(&chat[at].text).chars().take(MAX_SAID_CHARS).collect())
}

fn is_a_question(line: &ChatMessage) -> bool {
    !is_workflow_line(line) && asks_something(&line.text)
}

/// Whether `line`, written after the person's message, ends the planning. A
/// line of a workflow is nobody's reply to it.
fn settles_it(line: &ChatMessage) -> bool {
    let brought_on = |widget: &AgUiWidget| match widget {
        AgUiWidget::WorkflowPlan(_) => true,
        AgUiWidget::WorkLog(work) => work.planned_or_built_a_workflow(),
        _ => false,
    };
    !is_workflow_line(line) && (line.speaker.is_some() || line.widgets.iter().any(brought_on))
}

/// Whether `message` is a plain yes to the plan that waits in `chat`, so that
/// Sovra can say itself where the plan is started. A yes to a question the
/// helper asked after that, about something else, is the helper's to read.
pub fn answers_the_plan(message: &str, chat: &[ChatMessage]) -> bool {
    if !agrees(message) {
        return false;
    }
    let begun = chat
        .iter()
        .rposition(|line| line.role == MessageRole::User)
        .map_or(0, |at| at + 1);
    let reply = &chat[begun..];
    latest_plan(reply).is_some()
        || !reply
            .iter()
            .any(|line| !is_workflow_line(line) && asks_something(&line.text))
}

/// Whether there is a question in `words`.
pub fn asks_something(words: &str) -> bool {
    words.contains(['?', '？', '؟'])
}

/// The longest reply that is only a question.
const MAX_QUESTION_CHARS: usize = 400;

/// Whether `reply` is a question for the person and nothing more. A plan that
/// was written out as text and ends with "Shall I go on?" is none, and neither is
/// "There are 12 files. Is that right?": nothing was looked at.
pub fn only_asks(reply: &str) -> bool {
    let is_listed = |line: &str| {
        let line = line.trim_start();
        line.starts_with(['-', '*', '\u{2022}', '{', '[', '<', '`'])
            || line
                .trim_start_matches(|letter: char| letter.is_ascii_digit())
                .strip_prefix(['.', ')'])
                .is_some_and(|rest| rest.len() < line.len() - 1)
    };
    let claims_a_number = || {
        reply
            .split_inclusive(['.', '!', '?', '？', '؟', '\n'])
            .any(|sentence| {
                !asks_something(sentence)
                    && sentence
                        .split_whitespace()
                        .any(|word| word.trim_matches(',').parse::<f64>().is_ok())
            })
    };
    asks_something(reply)
        && !claims_a_number()
        && reply.trim().chars().count() <= MAX_QUESTION_CHARS
        && !reply.lines().any(is_listed)
}

/// The longest question that is said after Sovra's own words.
const MAX_LAST_QUESTION_CHARS: usize = 200;

/// The question for the person in `reply`, when there is one only they can answer: "What
/// should happen after a no?" The rest of the reply is not looked at. A question a workflow
/// asks, which stands in quotes, is none, and neither is an offer such as "Shall I switch it
/// on?" or "Would you like anything else?".
pub fn asks_the_person(reply: &str) -> Option<String> {
    const OFFERS: [&str; 26] = [
        "turn it on",
        "turn it off",
        "turn on",
        "turned on",
        "switch it on",
        "switch it off",
        "switch on",
        "switched on",
        "run it",
        "run this",
        "try it",
        "test it",
        "test this",
        "anything else",
        "something else",
        "any other",
        "any changes",
        "other changes",
        "any adjustments",
        "look right",
        "look good",
        "sound good",
        "is this correct",
        "is that correct",
        "help you",
        "need help",
    ];
    let mut quoted = false;
    let mut now = String::new();
    let mut found = None;
    for letter in reply.chars() {
        match letter {
            '\u{201c}' => quoted = true,
            '\u{201d}' => quoted = false,
            '"' => quoted = !quoted,
            _ => {}
        }
        if letter != '\n' {
            now.push(letter);
        }
        if quoted {
            continue;
        }
        if asks_something(letter.encode_utf8(&mut [0; 4])) {
            found = Some(std::mem::take(&mut now));
        } else if matches!(letter, '.' | '!' | '\n' | ':') {
            now.clear();
        }
    }
    let question = found?;
    let question = question
        .trim()
        .trim_start_matches(['*', '-', '#', '>', ' '])
        .replace("**", "");
    let lower = question.to_lowercase();
    let is_an_offer = OFFERS.iter().any(|offer| lower.contains(offer));
    let is_short = question.chars().count() <= MAX_LAST_QUESTION_CHARS;
    (is_short && !is_an_offer && question.chars().any(char::is_alphabetic)).then_some(question)
}

fn latest_plan(chat: &[ChatMessage]) -> Option<&PlanCard> {
    chat.iter()
        .rev()
        .flat_map(|message| message.widgets.iter().rev())
        .find_map(|widget| match widget {
            AgUiWidget::WorkflowPlan(card) => Some(card),
            _ => None,
        })
}

fn is_answered(card: &PlanCard) -> bool {
    match card.standing {
        PlanStanding::Approved | PlanStanding::Built { .. } | PlanStanding::Declined => true,
        PlanStanding::Waiting | PlanStanding::Replaced | PlanStanding::Forgotten => false,
    }
}

/// What goes after `reply`, the whole reply of a turn that made neither the
/// plan it was asked for nor a build. `None` when it asks the person something:
/// then the next step is theirs, and they can see which.
pub fn note_without_a_plan(ask: PlanAsk, reply: &str) -> Option<String> {
    if asks_something(reply) {
        return None;
    }
    let note = match ask {
        PlanAsk::New => NO_PLAN,
        PlanAsk::Changed => NO_CHANGE,
    };
    Some(format!("{}{note}", before_note(reply)))
}

/// The same after the reply of a turn that was there to make a workflow and made none.
pub fn note_without_a_workflow(reply: &str) -> Option<String> {
    (!asks_something(reply)).then(|| format!("{}{NOT_MADE}", before_note(reply)))
}

#[cfg(test)]
#[path = "talk_tests.rs"]
mod tests;
