//! What a call leaves out of the person's words about a question, a time it made up, and an
//! answer nobody sees, said once.
//!
//! "Ask if I'm okay, then if yes say good, ask why" comes back from a small AI as a straight
//! list, with "Why?" to be answered with yes or no. Every step of it is right by itself, so
//! the checker has nothing to say. The call that would do it is made here out of the
//! helper's own steps and shown to it. It is only shown when Sovra would take it, and only
//! once in a turn: what the helper sends after that is what it means.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use serde_json::{Map, Value as Json, json};

use super::clock::may_say_when;
use super::guide::EXPAND;
use super::read::{Fork, is_a_fork, listed, opened};
use super::words::BY_HAND;
use super::{ANSWERED_WITH, ChangeAsked, EditsAsked, On, Refused, Wrong, edits_asked};
use crate::workflow_builder::ways::{WaysSaid, wants_words};
use crate::workflows::{
    AskKind, AskStep, BuiltinAction, Definition, IfStep, Part, Step, StepId, When, apply_edits,
    in_quotes, unused_results,
};

/// How much of the person's words is said back to the helper.
const MAX_SAID_CHARS: usize = 300;

/// One thing a call can get wrong that the checker has nothing to say of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum LeftOut {
    /// A question that only words answer takes a yes or a no.
    OwnWords,
    /// The person said what comes after a yes or a no, and nothing depends on an answer.
    Ways,
    /// The person said what is done after a no, and nothing is.
    AfterNo,
    /// It starts by itself, and the person said nothing of a time.
    ByHand,
    /// The AI writes something that nobody sees and no step uses.
    Unsaid,
}

/// Why `made`, which is what Sovra read out of `asked`, is not taken yet: what it leaves out
/// of `said`, the person's own words, with the call that has it. `None` when there is
/// nothing, when it is among `told` already, or when Sovra would not take that call either.
pub fn left_out(
    asked: &ChangeAsked,
    made: &EditsAsked,
    on: &On<'_>,
    said: &str,
    told: &BTreeSet<LeftOut>,
) -> Option<(BTreeSet<LeftOut>, Refused)> {
    let ways = WaysSaid::in_words(said);
    // Without all of the chat nobody knows that they said nothing of it.
    let says_when = may_say_when(said) || on.told.is_none_or(may_say_when);
    let now = after(made, on)?;
    let mut lacks = lacking(on, &now, made, ways);
    if on.workflow.when == When::ByHand && now.when != When::ByHand && !says_when {
        lacks.insert(LeftOut::ByHand);
    }
    lacks.retain(|one| !told.contains(one));
    while !lacks.is_empty() {
        let call = put_right(asked, on, &now, ways, &lacks);
        let taken = edits_asked(&call, on).ok();
        let then = taken.and_then(|taken| Some((after(&taken, on)?, taken)));
        if let Some((then, taken)) = then
            // One question more than before is no better than what it has.
            && taken.asked_first.len() <= made.asked_first.len()
            && lacking(on, &then, &taken, ways).is_disjoint(&lacks)
            && (then.when == When::ByHand || !lacks.contains(&LeftOut::ByHand))
        {
            let refused = refused(&lacks, on, &now, &then, said, &call);
            return Some((lacks, refused));
        }
        // The other things alone may still be put right.
        lacks.pop_last();
    }
    None
}

fn after(made: &EditsAsked, on: &On<'_>) -> Option<Definition> {
    let applied = apply_edits(on.workflow, &made.edits, on.catalogue).ok()?;
    Some(applied.definition)
}

/// What `now` lacks that the workflow did not lack already.
fn lacking(on: &On<'_>, now: &Definition, made: &EditsAsked, ways: WaysSaid) -> BTreeSet<LeftOut> {
    let before = on.workflow;
    let mut lacks = BTreeSet::new();
    if new_answers(on, now).any(|(_, is_used)| !is_used) {
        lacks.insert(LeftOut::Unsaid);
    }
    if new_questions(before, now, made).any(wants_own_words) {
        lacks.insert(LeftOut::OwnWords);
    }
    let looks = |workflow: &Definition| -> Vec<Json> {
        let rows = workflow.outline();
        let ifs = rows.iter().filter(|row| matches!(row.step, Step::If(_)));
        ifs.map(|row| json!(row.step)).collect()
    };
    if ways.any() && looks(before) == looks(now) {
        lacks.insert(LeftOut::Ways);
    }
    let mut forks = new_forks(before, now).peekable();
    if ways.no_does && forks.peek().is_some() && forks.all(|way| way.otherwise.is_empty()) {
        lacks.insert(LeftOut::AfterNo);
    }
    lacks
}

/// The new questions that lead two ways, by what comes after their answer.
fn new_forks<'a>(before: &'a Definition, now: &'a Definition) -> impl Iterator<Item = &'a IfStep> {
    now.outline().into_iter().filter_map(move |row| {
        let Step::If(way) = row.step else {
            return None;
        };
        let asks = now.find(&way.left.step)?;
        (before.find(&way.id).is_none() && is_a_fork(asks, row.step)).then_some(way)
    })
}

/// The new steps in which the AI writes something, and whether another step uses it.
fn new_answers<'a>(on: &On<'a>, now: &'a Definition) -> impl Iterator<Item = (StepId, bool)> {
    let unused = unused_results(now, on.catalogue);
    let before = on.workflow;
    now.outline().into_iter().filter_map(move |row| {
        let Step::Do(step) = row.step else {
            return None;
        };
        let is_one = BuiltinAction::named(&step.action) == Some(BuiltinAction::AiAnswer);
        (is_one && before.find(&step.id).is_none())
            .then(|| (step.id.clone(), !unused.contains(&step.id)))
    })
}

/// The questions the change makes or words anew. One that Sovra put there is none.
fn new_questions<'a>(
    before: &'a Definition,
    now: &'a Definition,
    made: &'a EditsAsked,
) -> impl Iterator<Item = &'a AskStep> {
    now.outline().into_iter().filter_map(move |row| {
        let Step::AskMeFirst(asks) = row.step else {
            return None;
        };
        let is_ours = made.asked_first.iter().any(|one| one.question == asks.id);
        (!is_ours && before.find(&asks.id) != Some(row.step)).then_some(asks)
    })
}

fn wants_own_words(asks: &AskStep) -> bool {
    asks.answer == AskKind::Approval && wants_words(&words_of(asks))
}

/// The question without the results in it.
fn words_of(asks: &AskStep) -> String {
    let words = asks.question.0.iter().map(|part| match part {
        Part::Text(text) => text.as_str(),
        Part::From(_) => "…",
    });
    words.collect()
}

/// The call with what it lacks, made of its own steps.
fn put_right(
    asked: &ChangeAsked,
    on: &On<'_>,
    now: &Definition,
    ways: WaysSaid,
    lacks: &BTreeSet<LeftOut>,
) -> ChangeAsked {
    let before = on.workflow;
    let mut call = asked.clone();
    if lacks.contains(&LeftOut::OwnWords) {
        // A question is called as it was read, so that the call can name its answer.
        let mut names = now.outline().into_iter().filter_map(|row| match row.step {
            Step::AskMeFirst(asks) if before.find(&asks.id).is_none() && wants_own_words(asks) => {
                Some(asks.id.clone())
            }
            _ => None,
        });
        for part in [&mut call.edits, &mut call.steps] {
            *part = in_own_words(&opened(part), &mut names);
        }
    }
    if lacks.contains(&LeftOut::Ways) {
        call.steps = with_ways(&call.steps, before, ways);
    }
    if lacks.contains(&LeftOut::AfterNo) {
        call.steps = with_a_no(&opened(&call.steps), &mut false);
    }
    if lacks.contains(&LeftOut::ByHand) {
        call.when = json!(BY_HAND);
    }
    if lacks.contains(&LeftOut::Unsaid) {
        call.steps = with_what_is_said(&opened(&call.steps), &mut new_answers(on, now));
    }
    call
}

/// What stands under a "no" that was left out: only the helper has read what it is, and
/// if it sends this as it is, the person is asked for it.
fn after_a_no() -> Json {
    json!([{ "do": "chat.say", "text": { "blank": "What should it say after a no?" } }])
}

/// `written` with a "no" for the first question that has only a "yes". `done` is whether it
/// was found already.
fn with_a_no(written: &Json, done: &mut bool) -> Json {
    match written {
        Json::Array(items) => items
            .iter()
            .map(|item| with_a_no(&opened(item), done))
            .collect(),
        Json::Object(parts) => {
            let mut now = parts.clone();
            if !*done && Fork::of(written).is_some_and(|fork| !fork.has_a_no()) {
                *done = true;
                now.insert("no".to_owned(), after_a_no());
            }
            for part in now.values_mut().filter(|part| part.is_array()) {
                *part = with_a_no(part, done);
            }
            Json::Object(now)
        }
        other => other.clone(),
    }
}

/// Every list of steps in `written`, with a step that says it after each answer of the AI
/// that no step uses. `answers` are those steps as they were read, in the same order.
fn with_what_is_said(written: &Json, answers: &mut impl Iterator<Item = (StepId, bool)>) -> Json {
    match written {
        Json::Array(items) => {
            let mut now = Vec::new();
            for item in items.iter().map(opened) {
                let is_one =
                    item.get("do").and_then(Json::as_str) == Some(BuiltinAction::AiAnswer.name());
                let found = is_one.then(|| answers.next()).flatten();
                let mut item = with_what_is_said(&item, answers);
                let Some((id, false)) = found else {
                    now.push(item);
                    continue;
                };
                if let Json::Object(parts) = &mut item {
                    parts.insert("id".to_owned(), json!(id));
                }
                now.push(item);
                now.push(says_it(&id));
            }
            Json::Array(now)
        }
        Json::Object(parts) => parts
            .iter()
            .map(|(name, part)| {
                let part = match part {
                    Json::Array(_) => with_what_is_said(part, answers),
                    other => other.clone(),
                };
                (name.clone(), part)
            })
            .collect::<Map<String, Json>>()
            .into(),
        other => other.clone(),
    }
}

/// The step that says what the AI wrote in the step `id`.
fn says_it(id: &StepId) -> Json {
    json!({ "do": "chat.say", "text": format!("{{{id}.answer}}") })
}

/// Every question in `written` that wants words, answered in the person's own.
fn in_own_words(written: &Json, names: &mut impl Iterator<Item = StepId>) -> Json {
    match written {
        Json::Array(items) => items
            .iter()
            .map(|item| in_own_words(&opened(item), names))
            .collect(),
        Json::Object(parts) => {
            let asks = parts.get("ask").and_then(Json::as_str);
            let is_open = ["yes", "no", "then", "options", "answers", "fields"]
                .iter()
                .chain(&ANSWERED_WITH)
                .all(|part| !parts.contains_key(*part));
            let mut now: Map<String, Json> = parts
                .iter()
                .map(|(name, part)| {
                    let part = match part {
                        Json::Array(_) | Json::Object(_) => in_own_words(part, names),
                        other => other.clone(),
                    };
                    (name.clone(), part)
                })
                .collect();
            if is_open && asks.is_some_and(wants_words) {
                now.insert("answer".to_owned(), json!("text"));
                let is_new = !["id", "change"]
                    .iter()
                    .any(|name| parts.contains_key(*name));
                if let Some(name) = is_new.then(|| names.next()).flatten() {
                    now.insert("id".to_owned(), json!(name));
                }
            }
            Json::Object(now)
        }
        other => other.clone(),
    }
}

/// `steps` with the new ones after the first new yes-or-no question under its "yes".
fn with_ways(steps: &Json, before: &Definition, ways: WaysSaid) -> Json {
    let mut items: Vec<Json> = listed(steps).iter().map(opened).collect();
    let is_there = |item: &Json| {
        let id = item.get("id").and_then(Json::as_str);
        id.is_some_and(|id| before.find(&id.into()).is_some())
    };
    let is_yes_or_no = |item: &Json| {
        let asks = item.get("ask").and_then(Json::as_str);
        Fork::of(item).is_none()
            && asks.is_some_and(|asks| !wants_words(asks))
            && !["details", "answer"]
                .iter()
                .any(|part| item.get(*part).is_some())
    };
    let found = |new: bool| {
        items
            .iter()
            .position(|item| is_yes_or_no(item) && (!new || !is_there(item)))
    };
    let Some(at) = found(true).or_else(|| found(false)) else {
        return steps.clone();
    };
    let stays = items[at + 1..].iter().position(is_there);
    let end = stays.map_or(items.len(), |stays| at + 1 + stays);
    let after: Vec<Json> = items.drain(at + 1..end).collect();
    if let Json::Object(asks) = &mut items[at] {
        asks.remove("choices");
        asks.insert("yes".to_owned(), Json::Array(after));
        if ways.no_does {
            asks.insert("no".to_owned(), after_a_no());
        }
    }
    Json::Array(items)
}

fn refused(
    lacks: &BTreeSet<LeftOut>,
    on: &On<'_>,
    now: &Definition,
    then: &Definition,
    said: &str,
    call: &ChangeAsked,
) -> Refused {
    let mut refused = Refused::plain("Nothing was changed yet.");
    if lacks.contains(&LeftOut::OwnWords) {
        for row in now.outline() {
            let Step::AskMeFirst(asks) = row.step else {
                continue;
            };
            if !wants_own_words(asks) || on.workflow.find(&asks.id) == Some(row.step) {
                continue;
            }
            let id = asks.id.as_str();
            let mut why = format!(
                "The question {} takes only a yes or a no, and that is no answer to it. With \
                 \"answer\":\"text\" the person types one, and a later step has it as \
                 {{{id}.answer}}.",
                in_quotes(words_of(asks).trim())
            );
            if !then.uses_result_of(&asks.id) {
                let more = json!({
                    "do": "ai.answer", "id": "more", "question": EXPAND,
                    "text": format!("{{{id}.answer}}"),
                });
                let _ = write!(
                    why,
                    " No step uses it yet. When the workflow is to do something with it, put \
                     {{{id}.answer}} into the text of the step that does. The AI writes about it \
                     with {more} and then a step that says {{more.answer}}."
                );
            }
            refused.reasons.push(why);
        }
    }
    if lacks.contains(&LeftOut::Ways) {
        let said: String = said.trim().chars().take(MAX_SAID_CHARS).collect();
        refused.reasons.push(format!(
            "The person wrote: {} In this call nothing depends on an answer. What comes after a \
             yes goes under \"yes\" of the question, and what comes after a no under \"no\".",
            in_quotes(&said)
        ));
    }
    if lacks.contains(&LeftOut::AfterNo) {
        let said: String = said.trim().chars().take(MAX_SAID_CHARS).collect();
        refused.reasons.push(format!(
            "The person wrote: {} In this call nothing is done after a no. Put the steps for that \
             under \"no\" of the question.",
            in_quotes(&said)
        ));
    }
    if lacks.contains(&LeftOut::ByHand) {
        refused.reasons.push(
            "The person said nothing of when it starts. With \"when\":\"by hand\" it runs when \
             they press Run."
                .to_owned(),
        );
    }
    if lacks.contains(&LeftOut::Unsaid) {
        for (id, _) in new_answers(on, now).filter(|(_, is_used)| !is_used) {
            refused.reasons.push(format!(
                "Nobody sees what the AI writes in the step \"{id}\": no step uses it. This step \
                 after it says it: {}",
                says_it(&id)
            ));
        }
    }
    let write: Map<String, Json> = ChangeAsked::PARTS
        .iter()
        .zip([
            &call.name,
            &call.when,
            &call.steps,
            &call.after,
            &call.before,
            &call.edits,
        ])
        .filter(|(_, part)| !part.is_null())
        .map(|(name, part)| ((*name).to_owned(), part.clone()))
        .collect();
    refused
        .with_fix(
            "Send the call under \"write\", with what the person asked for in it. If your own \
             call is what they want, send it again as it was.",
        )
        .because_of(vec![Wrong {
            at: "the whole call".to_owned(),
            why: "is written like this:".to_owned(),
            write: Some(Json::Object(write)),
        }])
}

#[cfg(test)]
mod tests {
    use super::super::short::long;
    use super::*;
    use crate::Timestamp;
    use crate::time_zone::LocalZone;
    use crate::workflows::{WorkflowId, builtin_actions};

    const SAID: &str = "add another block after hello that asks if I'm okay and waits for a \
                        respoonse, then if yes say good, ask why and expand";

    fn say(words: &str) -> Json {
        json!({ "say": words })
    }

    /// As the helper is shown it.
    fn asks_what_to_say() -> Json {
        super::super::short(after_a_no())
    }

    /// What is said of `steps`, sent to an empty workflow.
    fn of(steps: &Json, said: &str, told: &[LeftOut]) -> Option<(BTreeSet<LeftOut>, Refused)> {
        let workflow = Definition::draft(WorkflowId::from("w"), "Hello");
        let catalogue = builtin_actions();
        let zone = LocalZone::utc();
        let on = On {
            workflow: &workflow,
            catalogue: &catalogue,
            now: Timestamp(1),
            zone: &zone,
            steps_are_all: false,
            told: Some(said),
        };
        let asked = ChangeAsked {
            steps: long(steps),
            ..ChangeAsked::default()
        };
        let made = edits_asked(&asked, &on).expect("the call is read");
        left_out(&asked, &made, &on, said, &told.iter().copied().collect())
    }

    fn write(refused: &Refused) -> &Json {
        refused.wrong[0].write.as_ref().unwrap()
    }

    /// What qwen3-coder:30b sent, word for word.
    #[test]
    fn a_straight_list_is_shown_once_as_the_call_that_does_what_was_asked() {
        let sent = json!([
            { "ask": "Are you okay?" }, say("Good!"), { "ask": "Why?" }, say("Let's expand on that."),
        ]);
        let (lacks, refused) = of(&sent, SAID, &[]).expect("both are left out");
        assert_eq!(lacks, BTreeSet::from([LeftOut::OwnWords, LeftOut::Ways]));
        assert_eq!(
            write(&refused),
            &json!({ "steps": [{ "ask": "Are you okay?", "yes": [
                say("Good!"),
                { "ask": "Why?", "id": "ask-2", "answer": "text" },
                say("Let's expand on that."),
            ] }] })
        );
        let words = refused.reasons.join(" ");
        for part in ["\"Why?\"", "{ask-2.answer}", "ai.answer", "if yes say good"] {
            assert!(words.contains(part), "{part}: {words}");
        }
        // The call it shows is taken, and so is the same call the second time.
        assert!(of(&write(&refused)["steps"], SAID, &[]).is_none());
        assert!(of(&sent, SAID, &[LeftOut::OwnWords, LeftOut::Ways]).is_none());
        // One that puts one of the two right hears of the other.
        let half = json!([
            { "ask": "Are you okay?" }, say("Good!"), { "ask": "Why?", "answer": "text" }
        ]);
        let (lacks, _) = of(&half, SAID, &[LeftOut::OwnWords]).unwrap();
        assert_eq!(lacks, BTreeSet::from([LeftOut::Ways]));
    }

    #[test]
    fn what_was_not_asked_for_is_not_missing() {
        let plain = json!([{ "ask": "Is that right?" }, say("Good!")]);
        assert!(of(&plain, "ask me whether it is right and say good", &[]).is_none());
        let forked = json!([{ "ask": "Okay?", "yes": [say("Good!")] }]);
        assert!(of(&forked, SAID, &[]).is_none());
        // With choices a what is answered.
        let choose = json!([{ "ask": "What is it?", "choices": ["Tea", "Coffee"] }, say("Fine.")]);
        assert!(of(&choose, "ask me what it is and say fine", &[]).is_none());
    }

    /// The one question before a step that needs it is that question, and a second one
    /// would only be asked twice.
    #[test]
    fn a_yes_before_a_step_that_needs_one_is_enough() {
        let sent = json!([
            { "ask": "Move it?" },
            { "do": "files.move", "from": "/home/sam/In", "into": "/home/sam/Out", "file": "a.txt",
              "replace": true },
        ]);
        assert!(of(&sent, "ask me, and if yes move a.txt to Out", &[]).is_none());
    }

    /// "create a workflow that writes hello in the chat" was made to start at eight each day.
    #[test]
    fn a_time_nobody_named_is_shown_once_as_a_start_by_hand() {
        let workflow = Definition::draft(WorkflowId::from("w"), "New workflow");
        let catalogue = builtin_actions();
        let zone = LocalZone::utc();
        let of = |said: &str, told: &[LeftOut]| {
            let on = On {
                workflow: &workflow,
                catalogue: &catalogue,
                now: Timestamp(1),
                zone: &zone,
                steps_are_all: false,
                told: Some(said),
            };
            let asked = ChangeAsked {
                name: json!("Hello"),
                when: json!("every day at 8:00"),
                steps: long(&json!([say("Hello")])),
                ..ChangeAsked::default()
            };
            let made = edits_asked(&asked, &on).expect("the call is read");
            left_out(&asked, &made, &on, said, &told.iter().copied().collect())
        };
        let said = "create a workflow that writes hello in the chat";
        let (lacks, refused) = of(said, &[]).expect("nobody said eight");
        assert_eq!(lacks, BTreeSet::from([LeftOut::ByHand]));
        assert_eq!(
            write(&refused),
            &json!({ "name": "Hello", "when": "by hand", "steps": [say("Hello")] })
        );
        assert!(of(said, &[LeftOut::ByHand]).is_none());
        assert!(of("say hello every morning at 8", &[]).is_none());
    }

    /// Seen with qwen3-coder:30b, one time in five: it asks the AI and leaves it at that.
    #[test]
    fn what_the_ai_writes_and_nobody_sees_is_shown_once_with_a_step_that_says_it() {
        let asks = json!({ "ask": "Why?", "id": "why", "answer": "text" });
        let ai = json!({ "do": "ai.answer", "id": "expand", "question": "Say more about this.",
                         "text": "{why.answer}" });
        let sent = json!([{ "ask": "Are you okay?", "yes": [say("Good!"), asks, ai],
                            "no": [{ "stop": "Bye." }] }]);
        let (lacks, refused) = of(&sent, SAID, &[]).expect("nobody sees it");
        assert_eq!(lacks, BTreeSet::from([LeftOut::Unsaid]));
        assert_eq!(
            write(&refused)["steps"],
            json!([{ "ask": "Are you okay?",
                     "yes": [say("Good!"), asks, ai, say("{expand.answer}")],
                     "no": [{ "stop": "Bye." }] }])
        );
        assert!(refused.reasons[1].contains("\"expand\""), "{refused:?}");
        assert!(of(&write(&refused)["steps"], SAID, &[]).is_none());
        assert!(of(&sent, SAID, &[LeftOut::Unsaid]).is_none());
        // In a note it is seen, and a step without a name gets the one it was read by.
        let note = json!({ "do": "note.save", "title": "Why", "text": "{expand.answer}" });
        assert!(of(&json!([asks, ai, note]), "ask why and keep it", &[]).is_none());
        let nameless = json!([asks, { "do": "ai.answer", "question": "Say more about this.",
                                      "text": "{why.answer}" }]);
        let (_, refused) = of(&nameless, "ask why and expand", &[]).unwrap();
        let steps = &write(&refused)["steps"];
        let id = steps[1]["id"].as_str().expect("it has a name now");
        assert_eq!(steps[2], say(&format!("{{{id}.answer}}")));
    }

    #[test]
    fn a_way_for_a_no_is_given_a_place() {
        let sent = json!([{ "ask": "Are you okay?" }, say("Good!")]);
        let (_, refused) = of(
            &sent,
            "ask if I'm okay, if yes say good, if no say sorry",
            &[],
        )
        .unwrap();
        assert_eq!(
            write(&refused)["steps"],
            json!([{ "ask": "Are you okay?", "yes": [say("Good!")], "no": asks_what_to_say() }])
        );
        // One that only ends the workflow needs none.
        let stops = "ask if I'm okay, if yes say good, if no stop";
        let (_, refused) = of(&sent, stops, &[]).unwrap();
        assert_eq!(
            write(&refused)["steps"],
            json!([{ "ask": "Are you okay?", "yes": [say("Good!")] }])
        );
    }

    /// Seen with qwen3-coder:30b, one time in five.
    #[test]
    fn a_no_that_does_nothing_is_shown_once_where_the_person_said_what_it_does() {
        let said = "ask me if I have eaten, if no tell me to eat something, if yes ask what I ate \
                    and save it as a note";
        let yes = json!([
            { "ask": "What did you eat?", "id": "what", "answer": "text" },
            { "do": "note.save", "title": "Meal", "text": "{what.answer}" },
        ]);
        let sent = json!([{ "ask": "Have you eaten?", "id": "eat", "yes": yes }]);
        let (lacks, refused) = of(&sent, said, &[]).expect("the no is left out");
        assert_eq!(lacks, BTreeSet::from([LeftOut::AfterNo]));
        assert_eq!(
            write(&refused)["steps"],
            json!([{ "ask": "Have you eaten?", "id": "eat", "yes": yes, "no": asks_what_to_say() }])
        );
        assert!(refused.reasons[1].contains("if no tell me to eat something"));
        assert!(of(&sent, said, &[LeftOut::AfterNo]).is_none());
        let whole = json!([{ "ask": "Have you eaten?", "yes": yes, "no": [say("Eat!")] }]);
        assert!(of(&whole, said, &[]).is_none());
        let stops = "ask if I have eaten, if yes ask what and save it, if no stop";
        assert!(of(&sent, stops, &[]).is_none(), "a no ends it by itself");
    }
}
