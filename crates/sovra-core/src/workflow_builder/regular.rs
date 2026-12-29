//! What is asked for in a plain chat, comes back again and again, and is something a
//! workflow does by itself: "every day at 9 in the morning remind me to drink water".
//!
//! A plain chat has two ways to do something regularly. The schedule helper sends a prompt
//! to an AI at a time, and a workflow does its steps. Left to choose, an AI took now one
//! and now the other. Here it is decided from the person's own words, and for a workflow
//! only where both of these are certain:
//!
//! - **It repeats.** What is to be done once ("in 10 minutes", "tomorrow at 9") stays with
//!   the schedule helper.
//! - **A workflow does it by itself**: it reminds, tells, asks or notifies the person. What
//!   is for somebody else, or has to be looked up on the web, in the news or in the mail,
//!   stays with the schedule helper, and so does everything that says "schedule".
//!
//! Everything else is an ordinary message, and the AI chooses. When a message was taken for
//! a workflow and none came of it, it is answered as an ordinary one after all
//! ([`super::TurnFacts::gives_way`]).
//!
//! To take the rule back, take out its one call, in [`super::talk::asks_in_plain_words`].
//!
//! [`MayMake`] is the other half: how far the AI may go when it chooses a workflow itself.

use super::talk::{ELSEWHERE, POLITE, is_only_words, names_a_workflow, says_when, typed};
use super::waits_for_an_app;
use crate::mcp::McpService;

/// Whether `words`, what the person typed in small letters, ask for such a thing.
pub(super) fn is_for_a_workflow(words: &[&str]) -> bool {
    let is_in = |some: &[&str]| words.iter().any(|word| some.contains(word));
    if !repeats(words) || is_in(&NOT_BY_ITSELF) {
        return false;
    }
    let is_when = |word: &str| says_when(word) || BY_THEMSELVES.contains(&word);
    let mut to_do = words
        .iter()
        .copied()
        .skip_while(|word| POLITE.contains(word) || is_when(word));
    let order = [to_do.next(), to_do.next()].map(Option::unwrap_or_default);
    // "Remind me every day at 9 to drink water": the time may stand before what it is about.
    let about = |mut rest: &mut dyn Iterator<Item = &str>| {
        let is_theirs = |word: &str| matches!(word, "to" | "that");
        (&mut rest)
            .find(|word| is_theirs(word) || !is_when(word))
            .is_some_and(is_theirs)
    };
    match order {
        // What they are to do themselves is said and not done, whatever it is. What they
        // are reminded *of* may have to be looked up, and so may what is sent on.
        ["remind", "me"] => about(&mut to_do.clone()) || !is_in(&KEPT_IN_AN_APP),
        ["ask", "me"] => !sends_it_on(words),
        // "Tell me to stand up" says all there is to say. "Tell me how my shares do" has to
        // be looked up first.
        ["tell" | "notify" | "alert" | "warn", "me"] => about(&mut to_do),
        ["let", "me"] => to_do.next() == Some("know") && about(&mut to_do),
        [
            "send" | "give" | "show" | "set" | "make" | "create" | "a" | "another",
            next,
        ] => is_a_reminder(next) || to_do.take(NEAR_THE_ORDER).any(is_a_reminder),
        _ => false,
    }
}

/// Whether the helper may make a new workflow in its reply to an ordinary message, when it
/// chooses to by itself. It shows no plan first, so the person's own words have to call for
/// it: "look in my notes for the pages about tea" is there to be answered.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MayMake {
    #[default]
    No,
    /// The words are in a language Sovra does not read. A workflow that starts by itself is
    /// something regular, whatever they are.
    IfItStartsByItself,
    /// They name a workflow, or something that is done again and again.
    Yes,
}

impl MayMake {
    /// Read from what the person typed. `apps` are the ones they name, and `services` their
    /// connections.
    pub fn of(message: &str, apps: &[String], services: &[McpService]) -> Self {
        let typed = typed(message).to_lowercase();
        let words: Vec<&str> = typed
            .split(|letter: char| !letter.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .collect();
        let is_in = |some: &[&str]| words.iter().any(|word| some.contains(word));
        let is_out_of_reach = apps.is_empty() && (is_in(&ELSEWHERE) || is_in(&A_SCHEDULE));
        if !is_only_words(message)
            || is_out_of_reach
            || waits_for_an_app(&typed, apps, services)
            || super::talk::agrees(&typed)
        {
            Self::No
        } else if repeats(&words) || names_a_workflow(&typed) || is_in(&BY_ITSELF) {
            Self::Yes
        } else if words.is_empty() || is_in(&ENGLISH) {
            Self::No
        } else {
            Self::IfItStartsByItself
        }
    }
}

/// Something is to happen without the person.
const BY_ITSELF: [&str; 8] = [
    "always",
    "automate",
    "automated",
    "automatic",
    "automatically",
    "regularly",
    "routine",
    "whenever",
];
/// They mean a schedule, and there is a helper for those.
const A_SCHEDULE: [&str; 4] = ["schedule", "schedules", "scheduled", "scheduler"];
/// Words hardly any message in English is without, and that other languages do not have.
const ENGLISH: [&str; 35] = [
    "and", "are", "can", "could", "do", "does", "from", "hello", "hey", "hi", "how", "make", "my",
    "no", "ok", "okay", "please", "should", "show", "step", "sure", "tell", "thank", "thanks",
    "that", "the", "there", "this", "what", "when", "which", "with", "yes", "you", "your",
];

fn is_a_reminder(word: &str) -> bool {
    matches!(word, "reminder" | "reminders")
}

/// "me a short daily" may come before "reminder".
const NEAR_THE_ORDER: usize = 4;

/// Whether an answer is to go to somebody else: "ask me how I slept and send it to Anna".
fn sends_it_on(words: &[&str]) -> bool {
    words.windows(2).any(|pair| {
        matches!(pair[0], "send" | "forward" | "text" | "message" | "post") && pair[1] != "me"
    })
}

/// Whether `words` say that something is done again and again, as a workflow can start.
pub(super) fn repeats(words: &[&str]) -> bool {
    const TIMES: [&str; 18] = [
        "minute",
        "minutes",
        "hour",
        "hours",
        "day",
        "morning",
        "noon",
        "afternoon",
        "evening",
        "night",
        "week",
        "weekday",
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
    ];
    /// "Every single day", "every two hours". Not "every customer on Monday", and no
    /// workflow starts every second Monday.
    const BETWEEN: [&str; 10] = [
        "single", "two", "three", "four", "five", "six", "eight", "ten", "fifteen", "thirty",
    ];
    let is_time = |word: &&&str| TIMES.contains(*word) || **word == "sunday";
    let is_between =
        |word: &&&str| BETWEEN.contains(*word) || word.bytes().all(|byte| byte.is_ascii_digit());
    words.iter().enumerate().any(|(at, word)| {
        let mut next = words[at + 1..].iter();
        BY_THEMSELVES.contains(word)
            || (matches!(*word, "every" | "each")
                && next
                    .find(|word| !is_between(word))
                    .as_ref()
                    .is_some_and(is_time))
    })
}

/// Words that say it alone.
const BY_THEMSELVES: [&str; 13] = [
    "everyday",
    "daily",
    "weekly",
    "hourly",
    "nightly",
    "weekdays",
    "mondays",
    "tuesdays",
    "wednesdays",
    "thursdays",
    "fridays",
    "saturdays",
    "sundays",
];

/// With one of these in it, it is not certain that a workflow can do it by itself.
const NOT_BY_ITSELF: [&str; 27] = [
    // What is looked up, and what somebody else is reached by.
    "web",
    "website",
    "internet",
    "online",
    "news",
    "headlines",
    "weather",
    "forecast",
    "email",
    "emails",
    "mail",
    "mails",
    "inbox",
    "whatsapp",
    "telegram",
    "sms",
    // They mean a schedule.
    "schedule",
    "schedules",
    "scheduled",
    "scheduler",
    // What a start time of a workflow cannot say.
    "tomorrow",
    "tonight",
    "until",
    "till",
    "starting",
    "except",
    "other",
];

/// "Remind me of my tasks" wants to know which.
const KEPT_IN_AN_APP: [&str; 10] = [
    "appointments",
    "calendar",
    "meeting",
    "meetings",
    "task",
    "tasks",
    "tickets",
    "todo",
    "todos",
    "birthdays",
];

#[cfg(test)]
mod tests {
    use super::MayMake;
    use crate::workflow_builder::asks_in_plain_words;

    fn may(said: &str) -> MayMake {
        MayMake::of(said, &[], &[])
    }

    #[test]
    fn a_question_to_answer_now_makes_no_workflow_whatever_the_ai_calls() {
        for said in [
            "look in my Team notes for the pages about tea and tell me which ones there are",
            "ask me what I had for lunch and save it as a note",
            "what is in my downloads folder?",
            "every morning tell me the weather",
            "every Monday tell me which tasks are due",
            "schedule a summary of my notes every Friday",
            "/web-search what is done every day in Oslo",
            "",
        ] {
            assert_eq!(may(said), MayMake::No, "{said}");
        }
    }

    #[test]
    fn the_ai_may_choose_a_workflow_for_what_comes_back() {
        for said in [
            "every morning tell me something nice",
            "can you help me with a workflow for my downloads",
            "automate tidying up my downloads folder",
            "whenever I add a file, copy it to my backup",
        ] {
            assert_eq!(may(said), MayMake::Yes, "{said}");
        }
        // Nothing is read out of another language. Only what starts by itself is regular.
        for said in [
            "erinnere mich jeden Tag um 9 daran, Wasser zu trinken",
            "rappelle-moi chaque matin de boire un verre d'eau",
            "ذكرني كل يوم الساعة 9 بشرب الماء",
        ] {
            assert_eq!(may(said), MayMake::IfItStartsByItself, "{said}");
        }
        // An app they name is one a workflow can use.
        let named = ["Notion".to_owned()];
        let said = "every morning look through the news in my Notion";
        assert_eq!(
            MayMake::of(said, &named, &[]),
            MayMake::No,
            "it is not connected"
        );
    }

    #[test]
    fn what_repeats_and_needs_nothing_else_is_a_workflow() {
        for said in [
            "every day at 9 in the morning remind me to drink water",
            "Remind me to drink water every day at 3pm",
            "remind me every weekday at half past nine to write down my hours, please",
            "Can you remind me every Sunday to call mum?",
            "remind me every two hours to stand up and stretch",
            "Every 30 minutes tell me to look away from the screen",
            "daily at 8 remind me about my pills",
            "every evening at 8 ask me how my day was and save it as a note",
            "I want you to ask me every Friday at 5 what went well",
            "every morning let me know that it is time to take my pills",
            "Set up a daily reminder at 9 to drink water",
            "I need a reminder every day at 9 to drink water",
            "give me a reminder every Monday at 10 to water the plants",
        ] {
            assert!(asks_in_plain_words(said), "{said}");
        }
    }

    #[test]
    fn everything_else_stays_an_ordinary_message() {
        for said in [
            // Once.
            "remind me to drink water",
            "remind me in 10 minutes to take the cake out",
            "remind me tomorrow at 9 to call mum",
            "just once, at 5, tell me to leave",
            // For somebody else, or by another way.
            "every Sunday text mum that I love her",
            "tell Malik every morning to drink water",
            "every day at 9 remind me on WhatsApp to drink water",
            "every evening ask me how I slept and send it to Anna",
            // It has to be looked up first.
            "every morning tell me the weather",
            "every morning remind me of the news",
            "every day at 8 give me the headlines",
            "every Monday at 9 tell me which tasks are due",
            "every Monday remind me of my open tasks",
            "every evening tell me how my shares did",
            // They mean a schedule.
            "schedule a reminder every day at 9 to drink water",
            "add to my schedules: remind me every day to drink water",
            // No workflow starts so.
            "remind me every other day to water the plants",
            "remind me every month to pay the rent",
            // Nothing is to be done regularly.
            "remind me to call every customer on Monday",
            "look in my Team notes for the pages about tea and tell me which ones there are",
            "ask me what I had for lunch and save it as a note",
            "what do you remind me of every day?",
            "/web-search every day at 9 remind me to drink water",
        ] {
            assert!(!asks_in_plain_words(said), "{said}");
        }
    }
}
