//! The short form a person fills in with a few presses before a screen is made, so it
//! starts from what they want and not from what a model guessed.

use serde::{Deserialize, Serialize};

use super::ScreenLook;
use crate::skills::without_shortcuts;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskChoice {
    pub label: String,
    /// What choosing it means, in a few words.
    #[serde(default)]
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskQuestion {
    pub question: String,
    #[serde(alias = "options")]
    pub choices: Vec<AskChoice>,
    /// More than one answer may be chosen.
    #[serde(default)]
    pub several: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScreenQuestions {
    pub questions: Vec<AskQuestion>,
}

const LOOK_QUESTION: &str = "Which look do you like?";

impl ScreenQuestions {
    /// Tidies what the model asked and adds the look, which is always the person's choice.
    pub fn checked(mut self) -> Result<Self, String> {
        let tidy = |text: &str, max: usize| -> String {
            let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
            line.chars().filter(|c| !c.is_control()).take(max).collect()
        };
        for question in &mut self.questions {
            question.question = tidy(&question.question, 160);
            for choice in &mut question.choices {
                choice.label = tidy(&choice.label, 60);
                choice.detail = tidy(&choice.detail, 120);
            }
            question.choices.retain(|choice| !choice.label.is_empty());
            question.choices.truncate(5);
        }
        // The look is added below with choices Sovra can really draw, so a model's own
        // question about style would only ask the same thing twice.
        let about_looks = |question: &str| {
            let words = question.to_lowercase();
            [
                "look do",
                "style",
                "theme",
                "colour",
                "color",
                "visual",
                "aesthetic",
                "feel",
            ]
            .iter()
            .any(|word| words.contains(word))
        };
        self.questions.retain(|q| {
            !q.question.is_empty() && !about_looks(&q.question) && q.choices.len() >= 2
        });
        if self.questions.is_empty() {
            return Err("Ask one to three questions about what they want to see and do, each with two to five short choices.".into());
        }
        self.questions.truncate(3);
        self.questions.push(AskQuestion {
            question: LOOK_QUESTION.into(),
            choices: ScreenLook::ALL
                .iter()
                .map(|look| AskChoice {
                    label: look.label().into(),
                    detail: look.detail().into(),
                })
                .collect(),
            several: false,
        });
        Ok(self)
    }

    /// The form in words, for a place that shows only text, such as a paired phone.
    pub fn in_words(&self) -> String {
        let mut lines = vec!["Reply with what you would like, or say “you choose”.".to_owned()];
        for question in &self.questions {
            let choices: Vec<&str> = question.choices.iter().map(|c| c.label.as_str()).collect();
            lines.push(format!("- {} {}", question.question, choices.join(" / ")));
        }
        lines.join("\n")
    }

    /// The person's answers as the message their press sends. Questions left alone are
    /// handed to the model to decide, so nobody has to answer everything. The model wrote
    /// the questions and the choices, so no shortcut in them counts as the person's.
    pub fn answer(&self, chosen: impl Fn(usize, usize) -> bool) -> String {
        let mut lines = vec!["/build-ui Here is what I would like:".to_owned()];
        let mut open = false;
        for (at, question) in self.questions.iter().enumerate() {
            let picked: Vec<&str> = question
                .choices
                .iter()
                .enumerate()
                .filter(|(choice, _)| chosen(at, *choice))
                .map(|(_, choice)| choice.label.as_str())
                .collect();
            if picked.is_empty() {
                open = true;
            } else {
                lines.push(without_shortcuts(&format!(
                    "- {} {}",
                    question.question,
                    picked.join(", ")
                )));
            }
        }
        if open {
            lines.push("- You choose the rest.".into());
        }
        lines.join("\n")
    }

    /// Whether `words` are what a press of this form sends, whatever was chosen in it.
    pub fn sends(&self, words: &str) -> bool {
        let said = self.answer(|at, choice| {
            let question = &self.questions[at];
            let begins = without_shortcuts(&format!("- {} ", question.question));
            // A label can have a comma of its own.
            let label = without_shortcuts(&question.choices[choice].label);
            (words.lines())
                .filter_map(|line| line.strip_prefix(&begins))
                .any(|picked| format!(", {picked}, ").contains(&format!(", {label}, ")))
        });
        said == words
    }
}

/// The look someone pressed, read from the answers their press sent. It is applied
/// whatever the model passes on: small models forget it.
pub fn chosen_look(answers: &str) -> Option<ScreenLook> {
    let line = answers
        .lines()
        .find_map(|line| line.split_once(LOOK_QUESTION))?;
    ScreenLook::ALL
        .into_iter()
        .find(|look| line.1.trim() == look.label())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(choices: &[&str]) -> AskQuestion {
        AskQuestion {
            question: "What matters\n most?".into(),
            choices: choices
                .iter()
                .map(|label| AskChoice {
                    label: (*label).into(),
                    detail: String::new(),
                })
                .collect(),
            several: true,
        }
    }

    #[test]
    fn the_look_is_always_asked_and_skipped_questions_are_left_to_sovra() {
        let form = ScreenQuestions {
            questions: vec![
                ask(&["Deadlines", "Money", "Stages"]),
                ask(&["Only one"]),
                AskQuestion {
                    question: "Which style do you prefer?".into(),
                    ..ask(&["Plain", "Bold"])
                },
            ],
        }
        .checked()
        .expect("a form");
        assert_eq!(form.questions.len(), 2);
        assert_eq!(form.questions[0].question, "What matters most?");
        assert_eq!(
            form.answer(|question, choice| question == 0 && choice != 1),
            "/build-ui Here is what I would like:\n- What matters most? Deadlines, Stages\n- You choose the rest."
        );
        let last = form.questions.len() - 1;
        let pressed = form.answer(|question, choice| question == last && choice == 3);
        assert_eq!(chosen_look(&pressed), Some(ScreenLook::Technical));
        assert_eq!(chosen_look("make it bold"), None);
        for picked in [vec![], vec![(0, 0), (0, 2), (last, 1)], vec![(last, 3)]] {
            let words = form.answer(|question, choice| picked.contains(&(question, choice)));
            assert!(form.sends(&words), "{words}");
            assert!(!form.sends(&format!("{words} and more")));
        }
        assert!(!form.sends("Deadlines"));
        assert!(ScreenQuestions { questions: vec![] }.checked().is_err());
    }

    #[test]
    fn a_choice_the_model_wrote_never_names_a_skill_in_the_persons_answer() {
        let form = ScreenQuestions {
            questions: vec![ask(&["/pay-bills", "Money in/out"])],
        };
        assert_eq!(
            form.answer(|_, _| true),
            "/build-ui Here is what I would like:\n- What matters\n most? pay-bills, Money in/out"
        );
    }
}
