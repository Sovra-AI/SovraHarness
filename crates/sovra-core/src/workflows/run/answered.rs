//! What became of a question, in the words that follow it in a chat.

use super::super::board::{NO, YES};
use super::super::definition::{Value, Who};
use super::super::shown::in_quotes;
use super::super::summary::{capitalised, named_in, people_words};
use super::{Answer, AskKind, Asked, RunState, WaitAbout, WaitEnd, WaitId, WhenExpired};

const NOT_ANSWERED: &str = "The run ended before this was answered.";
const NOBODY_CARRIED_ON: &str = "Nobody answered, so it carried on.";
const NOBODY_IS_A_NO: &str = "Nobody answered in time, and no answer counts as a no.";
const DONE_AFTER_ALL: &str =
    "Sovra found out that it was done, so there is nothing left to answer.";
const NOT_DONE_AFTER_ALL: &str =
    "Sovra found out that it was not done, so there is nothing left to answer.";

impl RunState {
    /// How the question `wait` came to an end, said to the person. `None`
    /// while it is open, and for one that this run never asked.
    ///
    /// What was typed is given as it was typed: it is the person's own.
    pub fn end_of_question(&self, wait: &WaitId) -> Option<String> {
        let question = self.wait(wait)?;
        let fixed = match question.end.as_ref() {
            None if self.is_in_progress() => return None,
            None => NOT_ANSWERED,
            Some(WaitEnd::Answered { by, from, answer }) => {
                let from = from
                    .words()
                    .map_or_else(String::new, |from| format!(" {from}"));
                return Some(said(by, &from, answer, &question.opened.asked));
            }
            Some(WaitEnd::Expired) => {
                if let Some(second) = self.asked_again(wait) {
                    return Some(second);
                }
                match question.opened.expiry.map(|expiry| expiry.then) {
                    Some(WhenExpired::CarryOn) => NOBODY_CARRIED_ON,
                    Some(WhenExpired::Refuse | WhenExpired::AskSomeoneElse) | None => {
                        NOBODY_IS_A_NO
                    }
                }
            }
            Some(WaitEnd::Settled { happened: true }) => DONE_AFTER_ALL,
            Some(WaitEnd::Settled { happened: false }) => NOT_DONE_AFTER_ALL,
        };
        Some(fixed.to_owned())
    }

    /// Who the question went to after nobody answered it at first.
    fn asked_again(&self, wait: &WaitId) -> Option<String> {
        let mut again = wait.clone();
        match &mut again.about {
            WaitAbout::Question { round } => *round += 1,
            WaitAbout::Trouble { .. } => return None,
        }
        let second = self.wait(&again)?;
        Some(format!(
            "Nobody answered at first, so it also asked {}.",
            people_words(&second.opened.who)
        ))
    }
}

fn said(by: &Who, from: &str, answer: &Answer, asked: &Asked) -> String {
    let who = capitalised(&named_in(by, "you"));
    match answer {
        Answer::Yes => format!("{who} said yes{from}."),
        Answer::No => format!("{who} said no{from}."),
        Answer::Choice { option } => format!("{who} said {}{from}.", in_quotes(option)),
        Answer::Decision { choice } => {
            format!("{who} chose {}{from}.", in_quotes(asked.label_of(*choice)))
        }
        Answer::Form { values } => {
            let fields = match asked {
                Asked::Question {
                    answer: AskKind::Form { fields },
                    ..
                } => fields.as_slice(),
                Asked::Question { .. } | Asked::CannotTell { .. } | Asked::Failed { .. } => &[],
            };
            let filled: Vec<(&str, String)> = fields
                .iter()
                .filter_map(|field| Some((field.label.as_str(), typed(values.get(&field.name)?))))
                .collect();
            match filled.as_slice() {
                [] => format!("{who} answered{from}."),
                [(_, one)] if fields.len() == 1 && !one.contains('\n') => {
                    format!("{who} said \"{one}\"{from}.")
                }
                [(_, one)] if fields.len() == 1 => format!("{who} said{from}:\n\n{one}"),
                several => several
                    .iter()
                    .fold(format!("{who} answered{from}:"), |words, (label, value)| {
                        format!("{words}\n\n{} {value}", with_colon(label))
                    }),
            }
        }
    }
}

/// What the person answered, read out of the words that say so in a chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnAnswer {
    /// Only what they said.
    pub words: String,
    /// `from "Sam's phone"`, when it was not at this computer.
    pub from: Option<String>,
}

/// The answer in words that [`RunState::end_of_question`] gave, when it was the
/// person at this computer or on their phone who answered. `None` for anything else
/// that became of a question.
pub fn own_answer(told: &str) -> Option<OwnAnswer> {
    const FROM: &str = " from ";
    let told = told.trim_end().strip_prefix("You ")?;
    let answer = |words: String, from: Option<&str>| OwnAnswer {
        words,
        from: from.map(|from| format!("from {from}")),
    };
    if told.contains('\n') {
        // What was typed stands under who typed it.
        let (who, typed) = told.split_once(":\n\n")?;
        let (verb, from) = who
            .split_once(FROM)
            .map_or((who, None), |(verb, from)| (verb, Some(from)));
        let lines = typed.lines().map(str::trim_end);
        let typed: Vec<&str> = match verb {
            "said" => lines.collect(),
            // One field of a form under the other.
            "answered" => lines.filter(|line| !line.is_empty()).collect(),
            _ => return None,
        };
        return Some(answer(typed.join("\n"), from));
    }
    let (verb, said) = told.strip_suffix('.')?.split_once(' ')?;
    if !matches!(verb, "said" | "chose") {
        return None;
    }
    let Some(quoted) = said.strip_prefix('"') else {
        let (word, from) = said
            .split_once(FROM)
            .map_or((said, None), |(word, from)| (word, Some(from)));
        let word = match word {
            "yes" => YES,
            "no" => NO,
            _ => return None,
        };
        return Some(answer(word.to_owned(), from));
    };
    // What was typed can have quotes in it, and the name of a phone has none.
    let phone = |from: &str| {
        let named = from
            .strip_prefix('"')
            .and_then(|name| name.strip_suffix('"'));
        from == "a phone" || named.is_some_and(|name| !name.contains('"'))
    };
    match quoted.rsplit_once("\" from ") {
        Some((words, from)) if phone(from) => Some(answer(words.to_owned(), Some(from))),
        Some(_) | None => Some(answer(quoted.strip_suffix('"')?.to_owned(), None)),
    }
}

/// `label` so that what was typed beside it can follow it.
fn with_colon(label: &str) -> String {
    let label = label.trim();
    if label.ends_with(['?', ':']) {
        label.to_owned()
    } else {
        format!("{label}:")
    }
}

/// What was typed in one field. A form has fields for text, numbers and a yes
/// or a no, and for nothing else.
pub(super) fn typed(value: &Value) -> String {
    match value {
        Value::Text(text) => text.trim().to_owned(),
        Value::Number(number) => number.words(),
        Value::YesNo(true) => "yes".to_owned(),
        Value::YesNo(false) => "no".to_owned(),
        Value::List(_) | Value::Record(_) => "an answer".to_owned(),
    }
}
