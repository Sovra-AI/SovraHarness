//! The short way to write the step a workflow has most of: one that says something.
//!
//! An AI on a person's own computer writes a few words a second, and every word it writes
//! is waited for. So `{"do":"chat.say","text":"Hello"}` is `{"say":"Hello"}` wherever a
//! model reads or writes steps. It is turned into the long way as a call comes in
//! ([`long`]) and out of it as steps are shown ([`short`]), and nothing between the two
//! knows of it.

use serde_json::{Map, Value as Json, json};

use super::read::opened;

/// The short word.
pub(super) const SAY: &str = "say";
/// The action it stands for, and the one input that action has.
const LONG: (&str, &str) = ("chat.say", "text");
/// What holds steps inside of a step or an edit, under every name a model has for it.
const HOLDS_STEPS: [&str; 13] = [
    "yes",
    "if_yes",
    "on_yes",
    "then",
    "no",
    "if_no",
    "on_no",
    "otherwise",
    "else",
    "steps",
    "step",
    "add",
    "with",
];

/// `steps` with each step that is written the short way written the long way. Only a list
/// of steps is looked through: what a step is given is the person's or an app's own.
pub(super) fn long(steps: &Json) -> Json {
    match opened(steps) {
        Json::Array(items) => items.iter().map(long).collect(),
        Json::Object(parts) => Json::Object(long_step(parts)),
        other => other,
    }
}

fn long_step(parts: Map<String, Json>) -> Map<String, Json> {
    // With one of these beside it, it is two things at once, which the reader tells.
    let others = ["do", "action", "ask", "wait", "stop", LONG.1];
    let is_short = parts.contains_key(SAY) && !others.iter().any(|word| parts.contains_key(*word));
    let does = parts.get("do").or_else(|| parts.get("action"));
    // What an action is given can have any name.
    let is_an_action = does
        .and_then(Json::as_str)
        .is_some_and(|action| action.contains('.'));
    let mut now = Map::new();
    for (name, value) in parts {
        if is_short && name == SAY {
            now.insert("do".to_owned(), json!(LONG.0));
            now.insert(LONG.1.to_owned(), value);
        } else if !is_an_action && HOLDS_STEPS.contains(&name.as_str()) {
            now.insert(name, long(&value));
        } else {
            now.insert(name, value);
        }
    }
    now
}

/// `steps` with each step that says something written the short way, where that says all of
/// it.
pub(in crate::workflow_builder) fn short(steps: Json) -> Json {
    match steps {
        Json::Array(items) => items.into_iter().map(short).collect(),
        Json::Object(parts) => {
            let says = parts.get("do").and_then(Json::as_str) == Some(LONG.0);
            let all = |name: &String| ["do", "id", "change", LONG.1].contains(&name.as_str());
            let is_one = says && parts.contains_key(LONG.1) && parts.keys().all(all);
            Json::Object(
                parts
                    .into_iter()
                    .filter(|(name, _)| !(is_one && name == "do"))
                    .map(|(name, value)| {
                        if is_one && name == LONG.1 {
                            (SAY.to_owned(), value)
                        } else if HOLDS_STEPS.contains(&name.as_str()) {
                            (name, short(value))
                        } else {
                            (name, value)
                        }
                    })
                    .collect(),
            )
        }
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_that_says_something_is_short_outside_and_long_inside() {
        let outside = json!([
            { "id": "say", "say": "Hello" },
            { "ask": "Are you okay?", "yes": [{ "say": "Good!" }], "no": [{ "say": "Oh." }] },
            { "if": "{list.count}", "is_more_than": 3, "then": [{ "say": "Many" }] },
        ]);
        let inside = json!([
            { "id": "say", "do": "chat.say", "text": "Hello" },
            { "ask": "Are you okay?", "yes": [{ "do": "chat.say", "text": "Good!" }],
              "no": [{ "do": "chat.say", "text": "Oh." }] },
            { "if": "{list.count}", "is_more_than": 3,
              "then": [{ "do": "chat.say", "text": "Many" }] },
        ]);
        assert_eq!(long(&outside), inside);
        assert_eq!(short(inside.clone()), outside);
        // What is long already stays as it is, and a list may come as a text.
        assert_eq!(long(&inside), inside);
        assert_eq!(long(&json!(outside.to_string())), inside);
    }

    #[test]
    fn only_a_step_is_read_so_and_never_what_a_step_is_given() {
        for untouched in [
            json!([{ "do": "note.save", "title": "A", "text": "{\"say\":\"Hello\"}" }]),
            json!([{ "do": "notion.write", "blocks": [{ "say": "Hello" }] }]),
            // Two things at once: the reader says so.
            json!([{ "do": "files.list", "say": "Hello" }]),
            json!([{ "ask": "What?", "say": "Hello" }]),
            json!([{ "do": "notion.write", "then": [{ "say": "Hello" }] }]),
            json!("say"),
            json!(null),
        ] {
            assert_eq!(long(&untouched), untouched);
        }
        // An input it does not know is kept in sight.
        let more = json!({ "do": "chat.say", "text": "Hello", "title": "Hi" });
        assert_eq!(short(more.clone()), more);
    }
}
