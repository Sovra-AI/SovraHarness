//! Text a person writes with values from earlier steps in it: a box to type
//! in, where each such value is one chip that moves and goes as one letter.
//!
//! The box is the kit's own text box with its inline pieces. What it holds is
//! also written as one plain string ([`written`]), the words as they are and
//! every value between marks no person types, so that the editor compares,
//! keeps and sends it like the text of any other box.

use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::component::input::{
    InlineToken, InlineTokenContext, InputContent, Textarea, TextareaState,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Entity, IntoElement as _, ParentElement as _, SharedString,
    Styled as _, Window, div,
};
use sovra_core::workflows::{Hue, Part, Piece, Reference, StepId, Template};

use super::super::look;

/// Around a value: its step, then each part of where it is in what the step
/// gave. They are Unicode's own marks for a note inside a line, which no
/// keyboard types.
const OPENS: char = '\u{fff9}';
const GOES_ON: char = '\u{fffa}';
const CLOSES: char = '\u{fffb}';
const MARKS: [char; 3] = [OPENS, GOES_ON, CLOSES];

/// `words` without the marks, and with one kind of line break: a text box
/// makes them all the same.
fn plain(words: &str) -> String {
    words
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace(MARKS, "")
}

fn marked(reference: &Reference) -> String {
    let mut marked = String::from(OPENS);
    marked.push_str(&reference.step.to_string().replace(MARKS, ""));
    for part in &reference.field {
        marked.push(GOES_ON);
        marked.push_str(&part.replace(MARKS, ""));
    }
    marked.push(CLOSES);
    marked
}

/// `template` as one string.
pub(super) fn written(template: &Template) -> String {
    template
        .0
        .iter()
        .map(|part| match part {
            Part::Text(words) => plain(words),
            Part::From(reference) => marked(reference),
        })
        .collect()
}

/// The text a string of [`written`] stands for.
pub(super) fn read(written: &str) -> Template {
    let mut parts = Vec::new();
    let mut rest = written;
    while let Some((words, after)) = rest.split_once(OPENS) {
        if !words.is_empty() {
            parts.push(Part::Text(words.to_owned()));
        }
        let Some((inside, after)) = after.split_once(CLOSES) else {
            // A mark by itself is nothing a person wrote.
            rest = after;
            continue;
        };
        let mut names = inside.split(GOES_ON);
        if let Some(step) = names.next().filter(|step| !step.is_empty()) {
            parts.push(Part::From(Reference {
                step: StepId::from(step),
                field: names.map(str::to_owned).collect(),
            }));
        }
        rest = after;
    }
    if !rest.is_empty() {
        parts.push(Part::Text(rest.to_owned()));
    }
    Template(parts)
}

/// What each value is called on its chip, by how it is written.
pub(super) type Chips = Rc<HashMap<String, (SharedString, Hue)>>;

/// What the values of `template` are called, as `name` names each.
pub(super) fn chips_of(template: &Template, name: impl Fn(&Reference) -> Piece) -> Chips {
    Rc::new(
        template
            .0
            .iter()
            .filter_map(|part| match part {
                Part::Text(_) => None,
                Part::From(reference) => Some((marked(reference), called(&name(reference)))),
            })
            .collect(),
    )
}

/// The words of a chip as a text box takes them: on one line, and some.
fn called(piece: &Piece) -> (SharedString, Hue) {
    let (words, hue) = match piece {
        Piece::Words(words) => (words, Hue::Flow),
        Piece::Chip { words, hue } => (words, *hue),
    };
    let line: String = words
        .chars()
        .map(|one| {
            if one.is_control() || matches!(one, '\u{2028}' | '\u{2029}') {
                ' '
            } else {
                one
            }
        })
        .collect();
    let line = line.trim();
    (
        SharedString::from(if line.is_empty() {
            "a value".to_owned()
        } else {
            line.to_owned()
        }),
        hue,
    )
}

/// The piece a box holds for `reference`.
pub(super) fn token(reference: &Reference, name: &Piece) -> InlineToken {
    InlineToken::new(marked(reference), called(name).0)
}

/// What the box is filled with for a string of [`written`].
pub(super) fn content(written: &str, chips: &Chips) -> InputContent {
    let mut text = String::new();
    let mut found = Vec::new();
    for part in read(written).0 {
        match part {
            Part::Text(words) => text.push_str(&words),
            Part::From(reference) => {
                let id = marked(&reference);
                let words = chips
                    .get(&id)
                    .map_or_else(|| SharedString::from("a value"), |(words, _)| words.clone());
                let from = text.len();
                text.push_str(&words);
                found.push((from..text.len(), InlineToken::new(id, words)));
            }
        }
    }
    // A chip that cannot stand where it is, as one right after a letter it
    // would join, leaves its words: nothing is lost, and the next save keeps
    // what the workflow holds until the person changes the text.
    found
        .into_iter()
        .fold(InputContent::new(text), |content, (range, token)| {
            content.clone().with_token(range, token).unwrap_or(content)
        })
}

/// What `state` holds, as [`written`] writes it.
pub(super) fn text_of(state: &TextareaState) -> String {
    let content = state.content();
    let text = content.text();
    let mut written = String::new();
    let mut at = 0;
    for span in content.tokens() {
        let range = span.range();
        written.push_str(&plain(&text[at..range.start]));
        written.push_str(span.token().id());
        at = range.end;
    }
    written.push_str(&plain(&text[at..]));
    written
}

/// Whether a chip in `state` has another name by now: the step it is from was
/// given one.
pub(super) fn is_called_otherwise(state: &TextareaState, chips: &Chips) -> bool {
    state.content().tokens().iter().any(|span| {
        let token = span.token();
        chips
            .get(token.id().as_ref())
            .is_some_and(|(words, _)| words != token.text())
    })
}

/// Puts `reference` where the writing mark is, with room round it, and leaves
/// the mark after it.
pub(super) fn put_in(
    input: &Entity<TextareaState>,
    reference: &Reference,
    name: &Piece,
    window: &mut Window,
    cx: &mut App,
) {
    let token = token(reference, name);
    input.update(cx, |state, cx| {
        let text = state.value();
        let picked = state.selected_range();
        let before = text.get(..picked.start).unwrap_or_default();
        // Two values, or a word and a value, would run into each other.
        if before.chars().next_back().is_some_and(|last| !last.is_whitespace()) {
            state.replace(" ", window, cx);
        }
        // The box takes a piece wherever its writing mark can be.
        if state.replace_with_token(token, window, cx).is_ok() {
            let after = state.value();
            let next = after
                .get(state.cursor()..)
                .and_then(|rest| rest.chars().next());
            if next.is_some_and(char::is_alphanumeric) {
                state.replace(" ", window, cx);
            }
        }
    });
}

/// The writing mark goes to the end of the text, where a person goes on.
pub(super) fn go_to_end(
    input: &Entity<TextareaState>,
    window: &mut Window,
    cx: &mut App,
) {
    input.update(cx, |state, cx| {
        let end = state.value().len();
        state.set_selected_range(end..end, cx);
        state.focus(window, cx);
    });
}

/// The box with its chips.
pub(super) fn draw(
    input: &Entity<TextareaState>,
    name: SharedString,
    chips: Chips,
) -> AnyElement {
    Textarea::new(input)
        .appearance(false)
        .bordered(false)
        .aria_label(name)
        .token(move |piece: &InlineTokenContext, _, cx| {
            let token = piece.token();
            let hue = chips
                .get(token.id().as_ref())
                .map_or(Hue::Flow, |(_, hue)| *hue);
            div()
                .max_w(piece.available_width())
                .child(
                    look::chip(token.label().clone(), hue, cx)
                        .line_height(piece.line_height())
                        .when(piece.is_selected(), |chip| {
                            chip.bg(look::tone(hue, cx).ink.alpha(0.4))
                        }),
                )
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn from(step: &str, field: &[&str]) -> Part {
        Part::From(Reference {
            step: StepId::from(step),
            field: field.iter().map(|part| (*part).to_owned()).collect(),
        })
    }

    #[test]
    fn a_text_is_written_and_read_back_as_it_was() {
        for parts in [
            vec![],
            vec![Part::Text("Good morning.\nHow are you?".to_owned())],
            vec![from("ask", &["answer"])],
            vec![
                Part::Text("You said ".to_owned()),
                from("ask", &["answer"]),
                Part::Text(", and ".to_owned()),
                from("find", &[]),
                from("find", &["pages", "title"]),
            ],
        ] {
            let template = Template(parts);
            assert_eq!(read(&written(&template)), template);
        }
    }

    #[test]
    fn marks_and_line_breaks_somebody_else_wrote_change_nothing() {
        let odd = Template(vec![
            Part::Text(format!("a{OPENS}b{CLOSES}c\r\nd\re")),
            from("ask", &["answer"]),
        ]);
        assert_eq!(
            read(&written(&odd)),
            Template(vec![
                Part::Text("abc\nd\ne".to_owned()),
                from("ask", &["answer"])
            ])
        );
        // A mark that opens nothing is left out, and what follows stays.
        assert_eq!(
            read(&format!("one {OPENS}two")),
            Template(vec![
                Part::Text("one ".to_owned()),
                Part::Text("two".to_owned())
            ])
        );
    }

    #[test]
    fn a_box_holds_the_words_of_each_chip() {
        let template = Template(vec![
            Part::Text("Say more about ".to_owned()),
            from("ask", &["answer"]),
        ]);
        let chips = chips_of(&template, |_| Piece::Chip {
            words: "their\nanswer".to_owned(),
            hue: Hue::Ask,
        });
        let content = content(&written(&template), &chips);
        assert_eq!(content.text().as_ref(), "Say more about their answer");
        assert_eq!(content.tokens().len(), 1);
        assert_eq!(content.tokens()[0].range(), 15..27);
    }
}
