//! The Code helper's `question` tool, as `OpenCode`'s: the helper asks the developer
//! one or more multiple-choice questions mid-task and continues with the answers.
//! Each question also takes a typed answer, so options never need an "Other". The
//! runtime shows the card and waits; this file holds the shape, checks and the text
//! the helper reads back.

/// Most questions on one card.
pub const MAX_QUESTIONS: usize = 8;
/// Most options per question.
pub const MAX_OPTIONS: usize = 12;
/// `OpenCode`'s limit on the short label above a question.
pub const MAX_HEADER_CHARS: usize = 30;
/// Longest text in any one field.
pub const MAX_QUESTION_CHARS: usize = 2_000;
/// The label of the answer box every question gets.
pub const OWN_ANSWER_LABEL: &str = "Type your own answer";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionOption {
    /// Display text (1–5 words).
    pub label: String,
    pub description: String,
}

/// One question on the card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionPrompt {
    pub question: String,
    /// A very short label shown above it.
    pub header: String,
    pub options: Vec<QuestionOption>,
    /// Whether more than one option may be picked.
    pub multiple: bool,
}

/// The developer's reply to a card: one answer list per question (a picked option's
/// label, or typed text), or a dismissal, optionally with a note for the helper.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuestionReply {
    Answered(Vec<Vec<String>>),
    Dismissed { note: Option<String> },
}

/// Checks what the helper sent before a card is shown.
pub fn validate(questions: &[QuestionPrompt]) -> Result<(), String> {
    if questions.is_empty() {
        return Err("Ask at least one question.".to_owned());
    }
    if questions.len() > MAX_QUESTIONS {
        return Err(format!("Ask at most {MAX_QUESTIONS} questions at a time."));
    }
    for question in questions {
        if question.question.trim().is_empty() {
            return Err("Each question needs its text.".to_owned());
        }
        if question.header.trim().is_empty() || question.header.chars().count() > MAX_HEADER_CHARS {
            return Err(format!(
                "Each question needs a header of 1 to {MAX_HEADER_CHARS} characters."
            ));
        }
        if question.options.len() > MAX_OPTIONS {
            return Err(format!("Give at most {MAX_OPTIONS} options per question."));
        }
        let too_long = |text: &str| text.chars().count() > MAX_QUESTION_CHARS;
        if too_long(&question.question)
            || question
                .options
                .iter()
                .any(|option| too_long(&option.label) || too_long(&option.description))
        {
            return Err(format!(
                "Keep each question and option under {MAX_QUESTION_CHARS} characters."
            ));
        }
        if question
            .options
            .iter()
            .any(|option| option.label.trim().is_empty())
        {
            return Err("Each option needs a label.".to_owned());
        }
    }
    Ok(())
}

/// Checks a reply against its card: one answer list per question, a single answer
/// unless the question allows several, nothing blank or oversized.
pub fn check_reply(questions: &[QuestionPrompt], reply: &QuestionReply) -> Result<(), String> {
    let QuestionReply::Answered(answers) = reply else {
        return Ok(());
    };
    if answers.len() != questions.len() {
        return Err("Answer every question (an empty answer leaves one unanswered).".to_owned());
    }
    for (question, answer) in questions.iter().zip(answers) {
        if !question.multiple && answer.len() > 1 {
            return Err(format!("\"{}\" takes one answer.", question.header));
        }
        if answer
            .iter()
            .any(|text| text.trim().is_empty() || text.chars().count() > MAX_QUESTION_CHARS)
        {
            return Err("Answers can't be blank or over 2,000 characters.".to_owned());
        }
    }
    Ok(())
}

/// What the helper reads after the developer answers, worded as `OpenCode`'s.
pub fn model_content(questions: &[QuestionPrompt], answers: &[Vec<String>]) -> String {
    let formatted = questions
        .iter()
        .enumerate()
        .map(|(index, question)| {
            let answer = answers
                .get(index)
                .filter(|answer| !answer.is_empty())
                .map_or_else(|| "Unanswered".to_owned(), |answer| answer.join(", "));
            format!("\"{}\"=\"{answer}\"", question.question)
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "User has answered your questions: {formatted}. You can now continue with the user's answers in mind."
    )
}

#[cfg(test)]
mod tests {
    use super::{
        MAX_HEADER_CHARS, QuestionOption, QuestionPrompt, QuestionReply, check_reply,
        model_content, validate,
    };

    fn question(header: &str, multiple: bool) -> QuestionPrompt {
        QuestionPrompt {
            question: format!("Which {header}?"),
            header: header.to_owned(),
            options: vec![
                QuestionOption {
                    label: "Postgres (Recommended)".to_owned(),
                    description: "Matches production".to_owned(),
                },
                QuestionOption {
                    label: "SQLite".to_owned(),
                    description: "No server".to_owned(),
                },
            ],
            multiple,
        }
    }

    #[test]
    fn cards_are_checked_before_they_are_shown() {
        assert!(validate(&[question("Database", false)]).is_ok());
        assert!(validate(&[]).is_err());
        assert!(validate(&[question(&"h".repeat(MAX_HEADER_CHARS + 1), false)]).is_err());
        let mut blank = question("Database", false);
        blank.options[0].label = " ".to_owned();
        assert!(validate(&[blank]).is_err());
        let open = QuestionPrompt {
            options: Vec::new(),
            ..question("Name", false)
        };
        assert!(validate(&[open]).is_ok(), "a typed answer alone is fine");
    }

    #[test]
    fn replies_match_their_card() {
        let card = [question("Database", false), question("Extras", true)];
        let ok = QuestionReply::Answered(vec![
            vec!["SQLite".to_owned()],
            vec!["Logging".to_owned(), "Metrics".to_owned()],
        ]);
        assert!(check_reply(&card, &ok).is_ok());
        let two_for_one = QuestionReply::Answered(vec![
            vec!["SQLite".to_owned(), "Postgres".to_owned()],
            vec![],
        ]);
        assert!(check_reply(&card, &two_for_one).is_err());
        assert!(check_reply(&card, &QuestionReply::Answered(vec![vec![]])).is_err());
        assert!(check_reply(&card, &QuestionReply::Dismissed { note: None }).is_ok());
    }

    #[test]
    fn the_helper_reads_the_answers_like_opencode() {
        let card = [question("Database", false), question("Extras", true)];
        assert_eq!(
            model_content(&card, &[vec!["SQLite".to_owned()], vec![]]),
            "User has answered your questions: \"Which Database?\"=\"SQLite\", \
             \"Which Extras?\"=\"Unanswered\". You can now continue with the user's answers in mind."
        );
    }
}
