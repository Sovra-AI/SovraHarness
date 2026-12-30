//! What a step tells the AI to do, kept apart from what the AI is to read.
//!
//! A step for the AI may only be told the workflow's own words and a person's answers.
//! What a file, a folder or an app gave goes beside that, as the text to read. A small AI
//! writes "Summarise this: {read.text}" all in one. Where it is plain which part is
//! which, Sovra puts them apart by itself.

use super::words::braced;
use crate::workflows::{Input, Part, Reference, Template, Value};

/// The words after which a text only follows: "Summarise this {read.text}".
const NAMES_IT: [&str; 4] = ["this", "these", "following", "text"];
/// The words before the name of a thing: "Summarise the letter {read.text}".
const BEFORE_A_NAME: [&str; 6] = ["the", "this", "these", "my", "your", "following"];

/// The two put apart, in the easy form.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct PutApart {
    /// `None` when the order said nothing of its own.
    pub(super) order: Option<String>,
    pub(super) reads: String,
    /// Whether this is what was meant and nothing else can be. Otherwise other words stand
    /// where the read ones did, and the helper has to say it its own way, in the language
    /// it writes in.
    pub(super) is_plain: bool,
}

/// Puts what was read out of `order` and into `reads`, the text beside it. `None` when
/// nothing of `order` was read.
pub(super) fn put_apart(
    order: &Input,
    reads: Option<&Input>,
    was_read: impl Fn(&Reference) -> bool,
) -> Option<PutApart> {
    let is_read = |part: &Part| matches!(part, Part::From(from) if was_read(from));
    let order = parts(order)?;
    let first = order.iter().position(is_read)?;
    let last = order.iter().rposition(is_read)?;
    let (before, rest) = order.split_at(first);
    let (read, after) = rest.split_at(last + 1 - first);
    let given = reads.and_then(parts);
    let left = Left::of(before, after);
    // "{a.text} and {b.text}" is one thing to read. "{a.text} with {b.text}" may not be.
    let is_one = read.iter().all(|part| match part {
        Part::Text(text) => words(text).all(|word| word == "and"),
        Part::From(_) => is_read(part),
    });
    let is_there = |given: &[Part]| {
        let mut read = read.iter().filter(|part| is_read(part));
        read.all(|part| given.contains(part))
    };
    if is_one && left.stands_apart && left.says_something() {
        let reads = match &given {
            None => Some(read.to_vec()),
            Some(given) => is_there(given).then(|| given.clone()),
        };
        if let Some(reads) = reads {
            return Some(PutApart::new(left.parts(), reads, true));
        }
    }
    if is_one
        && !left.says_something()
        && let Some(given) = &given
        && !given.iter().any(is_read)
    {
        // The two the wrong way round.
        return Some(PutApart::new(given.clone(), read.to_vec(), true));
    }
    let mut all = given.unwrap_or_default();
    for part in read.iter().filter(|part| is_read(part)) {
        if !all.contains(part) {
            if !all.is_empty() {
                all.push(Part::Text("\n\n".to_owned()));
            }
            all.push(part.clone());
        }
    }
    let says_nothing = order.iter().all(|part| is_read(part) || is_empty(part));
    let named = order.iter().map(|part| match part {
        Part::From(from) if is_read(part) => Part::Text(name_of_it(from)),
        Part::From(_) | Part::Text(_) => part.clone(),
    });
    let order = if says_nothing {
        Vec::new()
    } else {
        named.collect()
    };
    Some(PutApart::new(order, all, false))
}

impl PutApart {
    fn new(order: Vec<Part>, reads: Vec<Part>, is_plain: bool) -> Self {
        Self {
            order: (!order.is_empty()).then(|| braced(&Template(order))),
            reads: braced(&Template(reads)),
            is_plain,
        }
    }
}

/// What a result is called in a sentence: `{list.count}` is "the count".
fn name_of_it(from: &Reference) -> String {
    let field = from.field.last().map_or("text", String::as_str);
    format!("the {}", field.replace('_', " "))
}

/// Whether there is no word in it.
fn is_empty(part: &Part) -> bool {
    match part {
        Part::Text(text) => words(text).next().is_none(),
        Part::From(_) => false,
    }
}

/// What an order still says without what was read in it.
struct Left {
    before: Vec<Part>,
    after: Vec<Part>,
    /// What was read stood by itself, and the words around it need nothing in its place.
    stands_apart: bool,
}

impl Left {
    fn of(before: &[Part], after: &[Part]) -> Self {
        let (mut before, mut after) = (before.to_vec(), after.to_vec());
        let mut lead = match before.last() {
            Some(Part::Text(_)) => text_of(before.pop()),
            Some(Part::From(_)) | None => String::new(),
        };
        let mut tail = match after.first() {
            Some(Part::Text(_)) => text_of(Some(after.remove(0))),
            Some(Part::From(_)) | None => String::new(),
        };
        // Quotation marks around it go with it.
        let marks = |mark: char| ['"', '\'', '`', '“', '”', '„', '«', '»'].contains(&mark);
        if lead.ends_with(marks) && tail.starts_with(marks) {
            lead.pop();
            tail.remove(0);
        }
        let ends_before = is_the_end(&lead);
        let begins_after = match tail.trim_start_matches(' ').chars().next() {
            None => true,
            Some(next) => next == '\n' || next.is_uppercase() || is_a_stop(next),
        };
        let stands_apart = is_named(&lead) || (ends_before && begins_after);
        if stands_apart {
            let mut said = lead.trim_end();
            // "Here is a letter: {read.text} What do they want?"
            let was_open = said.ends_with(':');
            said = said.trim_end_matches(':').trim_end();
            let mut next = tail.trim_start();
            if said.is_empty() && before.is_empty() {
                next = next.trim_start_matches(|mark| is_a_stop(mark) || mark == ' ');
            }
            let between = match next.chars().next() {
                None => "",
                Some(mark) if is_a_stop(mark) || said.is_empty() => "",
                Some(_) if was_open => ". ",
                Some(_) => " ",
            };
            (lead, tail) = (format!("{said}{between}"), next.to_owned());
        }
        before.push(Part::Text(lead));
        after.insert(0, Part::Text(tail));
        Self {
            before,
            after,
            stands_apart,
        }
    }

    /// Whether there is a word or an answer in it, and so something to do.
    fn says_something(&self) -> bool {
        !self.before.iter().chain(&self.after).all(is_empty)
    }

    fn parts(self) -> Vec<Part> {
        self.before.into_iter().chain(self.after).collect()
    }
}

/// Whether what comes before is said to its end, so that a text can only follow.
fn is_the_end(lead: &str) -> bool {
    let said = lead.trim_end_matches(' ');
    said.is_empty() || said.ends_with('\n') || said.ends_with(is_a_stop)
}

/// Whether the words before already say what it is: "the letter", "this".
fn is_named(lead: &str) -> bool {
    let mut words: Vec<String> = words(lead).collect();
    let last = words.pop();
    let is_in = |word: &Option<String>, list: &[&str]| {
        word.as_ref()
            .is_some_and(|word| list.contains(&word.as_str()))
    };
    is_in(&last, &NAMES_IT) || (last.is_some() && is_in(&words.pop(), &BEFORE_A_NAME))
}

fn is_a_stop(mark: char) -> bool {
    ['.', ':', ';', '?', '!', ','].contains(&mark)
}

/// The words of `text`, in small letters.
fn words(text: &str) -> impl Iterator<Item = String> {
    text.split(|letter: char| !letter.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
}

fn text_of(part: Option<Part>) -> String {
    match part {
        Some(Part::Text(text)) => text,
        Some(Part::From(_)) | None => String::new(),
    }
}

fn parts(input: &Input) -> Option<Vec<Part>> {
    match input {
        Input::Value(Value::Text(text)) => Some(vec![Part::Text(text.clone())]),
        Input::From(from) => Some(vec![Part::From(from.clone())]),
        Input::Template(template) => Some(template.0.clone()),
        Input::Value(_) | Input::Blank { .. } => None,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value as Json, json};

    use super::super::read::Reader;
    use super::super::write::easy_step;
    use crate::workflows::{Definition, builtin_actions};

    const WHERE: &str = "/home/sam/Letters";

    /// The last of `steps` as Sovra read it, or what it says is wrong and the step to
    /// send in its place.
    fn read(steps: &[Json]) -> Result<Json, (String, Option<Json>)> {
        let catalogue = builtin_actions();
        let now = Definition::draft("art-1-0".into(), "Letters");
        let mut reader = Reader::new(&catalogue, &now);
        let steps = reader.steps(steps, &|number| format!("Step {number}"), 0);
        if let Some(wrong) = reader.wrong.pop() {
            return Err((wrong.why, wrong.write));
        }
        let (last, before) = steps.split_last().expect("a step");
        let before = super::super::read::known(before, &catalogue);
        Ok(easy_step(last, before, &catalogue))
    }

    fn after_a_file(asks: &Json) -> [Json; 3] {
        [
            json!({ "ask": "What do you want to know?", "id": "ask", "answer": "text" }),
            json!({ "do": "files.read_text", "id": "read", "folder": WHERE, "file": "a.txt" }),
            asks.clone(),
        ]
    }

    fn both(step: &Json) -> (&str, &str) {
        let said = |name: &str| step[name].as_str().unwrap_or("nothing");
        (said("question"), said("text"))
    }

    #[test]
    fn what_was_read_is_taken_out_of_what_the_ai_is_told_to_do() {
        for (question, order) in [
            ("Summarise this: {read.text}", "Summarise this"),
            (
                "Summarise this in two lines:\n\n{read.text}",
                "Summarise this in two lines",
            ),
            ("Summarise the letter {read.text}", "Summarise the letter"),
            (
                "Summarise the letter {read.text} in two lines.",
                "Summarise the letter in two lines.",
            ),
            (
                "Summarise this text: \"{read.text}\"",
                "Summarise this text",
            ),
            ("{read.text}\n\nWhat do they want?", "What do they want?"),
            ("What do they want? {read.text}", "What do they want?"),
            (
                "Here is a letter: {read.text}. What do they want?",
                "Here is a letter. What do they want?",
            ),
            (
                "Here is a letter: {read.text}\nWhat do they want?",
                "Here is a letter. What do they want?",
            ),
            (
                "Fasse diesen Brief zusammen: {read.text}",
                "Fasse diesen Brief zusammen",
            ),
            // What the person answered is theirs and stays.
            ("{ask.answer}: {read.text}", "{ask.answer}"),
            (
                "Look for {ask.answer} in this: {read.text}",
                "Look for {ask.answer} in this",
            ),
        ] {
            for text in [None, Some("{read.text}"), Some("")] {
                for asks in ["ai.answer", "ai.yes_no"] {
                    let mut step = json!({ "do": asks, "id": "more", "question": question });
                    if let Some(text) = text {
                        step["text"] = json!(text);
                    }
                    let now = read(&after_a_file(&step)).expect(question);
                    assert_eq!(both(&now), (order, "{read.text}"), "{question} {text:?}");
                }
            }
        }
    }

    #[test]
    fn two_things_that_were_read_go_there_together_and_the_two_the_wrong_way_round_change_places() {
        let step = json!({ "do": "ai.answer", "question": "Do these agree? {read.text} and {list.count}" });
        let mut steps = after_a_file(&step).to_vec();
        steps.insert(
            0,
            json!({ "do": "files.list", "id": "list", "folder": WHERE }),
        );
        let now = read(&steps).expect("one thing to read");
        assert_eq!(
            both(&now),
            ("Do these agree?", "{read.text} and {list.count}")
        );

        let turned =
            json!({ "do": "ai.answer", "question": "{read.text}", "text": "Summarise this." });
        let now = read(&after_a_file(&turned)).expect("it is plain which is which");
        assert_eq!(both(&now), ("Summarise this.", "{read.text}"));
    }

    #[test]
    fn what_was_made_of_a_file_is_as_good_as_read() {
        let short = json!({ "do": "ai.answer", "id": "short", "question": "Sum it up.", "text": "{read.text}" });
        let again = json!({ "do": "ai.answer", "id": "more", "question": "Say this in French: {short.answer}" });
        let mut steps = after_a_file(&short).to_vec();
        steps.push(again);
        assert_eq!(
            both(&read(&steps).expect("moved")),
            ("Say this in French", "{short.answer}")
        );
        // Made of the person's answer alone it is told as it stands.
        steps[2]["text"] = json!("{ask.answer}");
        steps[3]["text"] = json!("{ask.answer}");
        let now = read(&steps).expect("nothing of it was read");
        assert_eq!(
            both(&now),
            ("Say this in French: {short.answer}", "{ask.answer}")
        );
    }

    #[test]
    fn where_it_is_not_plain_the_helper_gets_the_step_to_send() {
        let holds = "(ai.answer) its \"question\" holds what a step read, which goes in \"text\"";
        for (question, text, order, reads) in [
            (
                "Does {read.text} mention rent?",
                None,
                "Does the text mention rent?",
                "{read.text}",
            ),
            (
                "Does {read.text} name {list.count}?",
                None,
                "Does the text name the count?",
                "{read.text}\n\n{list.count}",
            ),
            (
                "Compare with: {read.text}",
                Some("{list.count}"),
                "Compare with: the text",
                "{list.count}\n\n{read.text}",
            ),
        ] {
            let mut step = json!({ "do": "ai.answer", "id": "more", "question": question });
            if let Some(text) = text {
                step["text"] = json!(text);
            }
            let mut steps = after_a_file(&step).to_vec();
            steps.insert(
                0,
                json!({ "do": "files.list", "id": "list", "folder": WHERE }),
            );
            let (why, write) = read(&steps).expect_err(question);
            assert_eq!(why, format!("{holds}."));
            let mut write = write.expect("the step to send");
            assert_eq!(both(&write), (order, reads));
            write["id"] = json!("more");
            steps[3] = write;
            let now = read(&steps).expect("taken as it is told");
            assert_eq!(both(&now), (order, reads));
        }
    }

    #[test]
    fn an_order_that_is_only_what_was_read_is_asked_for() {
        let step = json!({ "do": "ai.answer", "question": "{read.text}" });
        let (why, write) = read(&after_a_file(&step)).expect_err("nothing says what to do");
        assert_eq!(
            why,
            "(ai.answer) its \"question\" holds only what a step read, which goes in \"text\". Say \
             in \"question\" what the AI is to do with it."
        );
        let write = write.expect("the step to send");
        assert_eq!(write["text"], "{read.text}");
        assert!(write["question"]["blank"].is_string(), "{write}");
    }
}
