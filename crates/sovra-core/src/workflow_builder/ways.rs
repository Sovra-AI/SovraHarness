//! What the person's own words say of the questions in a workflow: that something is to
//! come after a yes or after a no, and which question no yes or no can answer.
//!
//! A small AI makes a straight list out of "ask if I'm okay, then if yes say good, ask why":
//! three things after each other, and "Why?" to be answered with yes or no. What the words
//! say is certain enough to look at the list once more, and never enough to write it.

/// What is said to come after an answer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct WaysSaid {
    pub(super) yes: bool,
    pub(super) no: bool,
    /// After a no something is to be done, and it does not only end there.
    pub(super) no_does: bool,
}

impl WaysSaid {
    /// "if yes say good", "if I say no, stop", "otherwise tell me".
    pub(super) fn in_words(said: &str) -> Self {
        const WHEN: [&str; 4] = ["if", "when", "on", "after"];
        // What may stand between them: "if the answer is yes", "when I press no".
        const BETWEEN: [&str; 32] = [
            "a", "an", "and", "answer", "answered", "answers", "choose", "click", "get", "he", "i",
            "is", "it", "its", "it's", "my", "person", "pick", "press", "reply", "respond",
            "response", "s", "said", "say", "says", "she", "tap", "the", "they", "was", "we",
        ];
        // "If no, stop" is what a no does by itself.
        const ENDS: [&str; 9] = [
            "cancel", "end", "ends", "finish", "leave", "nothing", "quit", "skip", "stop",
        ];
        let words = words_of(said);
        let does = |after: usize| {
            let mut next = words[after..].iter().take(4).peekable();
            next.peek().is_some() && !next.any(|word| ENDS.contains(&word.as_str()))
        };
        let mut found = Self::default();
        let after_a_no = |found: &mut Self, after: usize| {
            found.no = true;
            found.no_does |= does(after);
        };
        for (at, word) in words.iter().enumerate() {
            let next = words.get(at + 1).map(String::as_str);
            match word.as_str() {
                "otherwise" => after_a_no(&mut found, at + 1),
                "or" if next == Some("else") => after_a_no(&mut found, at + 2),
                "if" if next == Some("so") => found.yes = true,
                "if" if next == Some("not") => after_a_no(&mut found, at + 2),
                _ => {}
            }
            if !WHEN.contains(&word.as_str()) {
                continue;
            }
            let answer = words
                .iter()
                .enumerate()
                .skip(at + 1)
                .take(6)
                .find(|(_, word)| !BETWEEN.contains(&word.as_str()) && *word != "you");
            match answer.map(|(at, word)| (at, word.as_str())) {
                Some((_, "yes" | "yeah" | "yep")) => found.yes = true,
                Some((at, "no" | "nope")) => after_a_no(&mut found, at + 1),
                _ => {}
            }
        }
        found
    }

    pub(super) const fn any(self) -> bool {
        self.yes || self.no
    }
}

/// Whether only words of the person's own answer `question`: "Why?", "What did you eat?".
/// It is the last thing asked that counts: "What now? Shall I go on?" takes a yes.
pub(super) fn wants_words(question: &str) -> bool {
    /// They begin a question with whatever comes next.
    const ASKS: [&str; 7] = ["why", "what", "how", "which", "who", "whom", "whose"];
    /// They begin one only before one of [`DOES`]: "When I am done, shall I go on?"
    const ASKS_BEFORE: [&str; 2] = ["when", "where"];
    const DOES: [&str; 18] = [
        "are", "can", "could", "did", "do", "does", "had", "has", "have", "is", "s", "shall",
        "should", "was", "were", "will", "would", "to",
    ];
    /// "Tell me what you ate."
    const TELLS: [&str; 5] = ["tell", "describe", "explain", "share", "write"];
    /// What may come first: "Okay, and why?"
    const FIRST: [&str; 14] = [
        "and", "but", "good", "great", "hello", "hey", "hi", "nice", "oh", "ok", "okay", "please",
        "so", "then",
    ];
    /// These ask for a yes: "What about a copy?", "Why not?"
    const OFFERS: [(&str, &str); 5] = [
        ("how", "about"),
        ("what", "about"),
        ("what", "if"),
        ("why", "not"),
        ("why", "don't"),
    ];
    let asked = question
        .split_inclusive(['.', '?', '!', '\n'])
        .rfind(|part| part.contains('?'))
        .unwrap_or(question);
    let words: Vec<String> = words_of(asked)
        .into_iter()
        .skip_while(|word| FIRST.contains(&word.as_str()))
        .collect();
    let Some(first) = words.first().map(String::as_str) else {
        return false;
    };
    let second = words.get(1).map_or("", String::as_str);
    if OFFERS.contains(&(first, second)) {
        return false;
    }
    // "What's", "how's".
    let begins = first.split('\'').next().unwrap_or(first);
    ASKS.contains(&begins)
        || TELLS.contains(&first)
        || (ASKS_BEFORE.contains(&begins) && (begins != first || DOES.contains(&second)))
}

/// Whether a message of the person wants to know something, beside what it wants done.
/// "Can you add a step?" does not.
pub(super) fn asks_to_know(said: &str) -> bool {
    const ASKS: [&str; 8] = ["am", "are", "did", "do", "does", "has", "is", "was"];
    said.split_inclusive(['.', '?', '!', '\n'])
        .filter(|part| part.contains('?'))
        .any(|part| {
            let words = words_of(part);
            let first = words.first().map_or("", String::as_str);
            ASKS.contains(&first) || wants_words(part)
        })
}

/// The words of a text in small letters, with nothing around them.
fn words_of(text: &str) -> Vec<String> {
    text.replace('’', "'")
        .to_lowercase()
        .split(|letter: char| !letter.is_alphanumeric() && letter != '\'')
        .map(|word| word.trim_matches('\''))
        .filter(|word| !word.is_empty())
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ways(said: &str) -> (bool, bool) {
        let said = WaysSaid::in_words(said);
        (said.yes, said.no)
    }

    #[test]
    fn what_comes_after_an_answer_is_read_in_the_ways_it_is_said() {
        for said in [
            "ask if I'm okay and waits for a respoonse, then if yes say good, ask why and expand",
            "If I say yes, say good.",
            "when the answer is yes save it",
            "Ask me, and if so copy it.",
            "on yes: save a note",
        ] {
            assert_eq!(ways(said), (true, false), "{said}");
        }
        for said in [
            "ask if it is right, if no stop",
            "copy it, otherwise tell me",
            "ask me first. If not, stop.",
            "if they answered no, say sorry",
            "say hello or else stop",
        ] {
            assert_eq!(ways(said), (false, true), "{said}");
        }
        assert_eq!(
            ways("If yes, save a note, and if no, say goodbye"),
            (true, true)
        );
        for said in [
            "ask me whether the number is right, and then show me a notification",
            "add a question that asks if I'm okay",
            "if there are no files, tell me",
            "tell me if the file contains yes-men",
            "say yes in the chat",
        ] {
            assert_eq!(ways(said), (false, false), "{said}");
        }
    }

    #[test]
    fn a_no_that_only_ends_it_is_told_from_one_that_does_something() {
        for said in [
            "ask me if I have eaten, if no tell me to eat something, if yes ask what I ate",
            "copy it, otherwise tell me",
            "ask me first. If not, say sorry.",
        ] {
            assert!(WaysSaid::in_words(said).no_does, "{said}");
        }
        for said in [
            "ask if it is right, if no stop",
            "say hello or else do nothing",
            "ask me first, and if the answer is no",
            "if yes say good",
        ] {
            assert!(!WaysSaid::in_words(said).no_does, "{said}");
        }
    }

    #[test]
    fn a_message_that_wants_to_know_something_is_no_request_alone() {
        for knows in [
            "add a goodbye. what does it do now?",
            "Say hi instead. Is that possible?",
            "why?",
        ] {
            assert!(asks_to_know(knows), "{knows}");
        }
        for wants in [
            "can you add a step that says goodbye?",
            "add a block that asks: what did you eat?",
            "say hi instead of hello",
        ] {
            assert!(!asks_to_know(wants), "{wants}");
        }
    }

    #[test]
    fn a_question_that_no_yes_or_no_answers_is_known() {
        for asks in [
            "Why?",
            "Okay, and why?",
            "What did you have for lunch?",
            "What's on your mind?",
            "How are you feeling today?",
            "Good! Why is that?",
            "Where are you?",
            "When did it start?",
            "Please tell me why",
            "There are 3 files. Which one is it?",
        ] {
            assert!(wants_words(asks), "{asks}");
        }
        for asks in [
            "Are you okay?",
            "Is that right?",
            "Shall I copy what is in there?",
            "What about a copy?",
            "Why not?",
            "When I am done, shall I go on?",
            "What now? Shall I go on?",
            "Do you know why?",
            "",
        ] {
            assert!(!wants_words(asks), "{asks}");
        }
    }
}
