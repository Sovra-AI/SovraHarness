//! The pieces an open card is built from: a labelled field, a row of choices
//! of which one is chosen, text with values from earlier steps in it, and the
//! list such a value is picked from.

use std::collections::BTreeMap;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window, div,
};
use sovra_core::workflows::{
    CardKind, EarlierResult, Input, Names, Piece, Reference, Shape, Step, StepId, Template, Wanted,
    earlier_results,
};

use super::super::look::{self, Face, TileSize};
use super::super::parts::{pressed_once, shown};
use super::{FieldId, Picker, StepEditor, TextBox, written};
use crate::design::{self, SovraStyled as _, TextRole};

/// The list of what earlier steps give.
const SOURCES: &str = "workflow-step-sources";

/// Which text that can hold values from earlier steps: an input of an action,
/// a question, or what a **Stop here** says.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(in super::super) enum Owner {
    Input(String),
    Question,
    Message,
}

impl Owner {
    pub(super) fn dom(&self) -> String {
        match self {
            Self::Input(input) => format!("input-{input}"),
            Self::Question => "question".to_owned(),
            Self::Message => "message".to_owned(),
        }
    }
}

/// One option of a row of choices: the end of its name on screen, and its
/// words.
pub(super) type Option2 = (&'static str, String);

pub(super) type Pick = Rc<dyn Fn(&mut StepEditor, usize, &mut Window, &mut Context<StepEditor>)>;

/// A handler for a row of choices.
pub(super) fn pick(
    run: impl Fn(&mut StepEditor, usize, &mut Window, &mut Context<StepEditor>) + 'static,
) -> Pick {
    Rc::new(run)
}

/// The values one earlier step gives that fit, for the list they are picked
/// from.
struct Gives {
    step: StepId,
    kind: CardKind,
    app: Option<String>,
    title: String,
    values: Vec<(Reference, Piece)>,
}

impl StepEditor {
    /// One line with an icon: a note, a finding, a reason.
    pub(super) fn line(
        id: String,
        icon: IconName,
        ink: Option<Hsla>,
        text: String,
        role: Role,
        cx: &App,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let text = shown(text);
        let line = h_flex()
            .id(SharedString::from(id))
            .test_support()
            .role(role)
            .aria_label(text.clone());
        // Something that appears by itself is read out when it does.
        let line = if matches!(role, Role::Alert | Role::Status) {
            design::announced(line)
        } else {
            line
        };
        let ink = ink.unwrap_or(t.text_secondary);
        line.w_full()
            .min_w_0()
            .items_start()
            .gap(t.space.small)
            .sovra_text(TextRole::Detail, cx)
            .text_color(ink)
            .child(
                div()
                    .flex_shrink_0()
                    .pt(t.space.hair)
                    .child(design::status_icon(icon, |icon| {
                        icon.size(t.board.icon_small).text_color(ink)
                    })),
            )
            .child(div().flex_1().min_w_0().whitespace_normal().child(text))
            .into_any_element()
    }

    /// Fields that belong together. `title` is the name over them, and what a
    /// screen reader calls the group.
    pub(super) fn section(
        id: &str,
        title: &str,
        cx: &App,
    ) -> impl IntoElement + ParentElement + use<> {
        let t = design::tokens(cx);
        let title = shown(title.to_owned());
        v_flex()
            .id(SharedString::from(id.to_owned()))
            .test_support()
            .role(Role::Group)
            .aria_label(title.clone())
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .child(Self::label(&title, cx))
    }

    /// The same with nothing written over it.
    pub(super) fn group(
        id: &str,
        name: &str,
        cx: &App,
    ) -> impl IntoElement + ParentElement + use<> {
        let t = design::tokens(cx);
        v_flex()
            .id(SharedString::from(id.to_owned()))
            .test_support()
            .role(Role::Group)
            .aria_label(shown(name.to_owned()))
            .w_full()
            .min_w_0()
            .gap(t.space.small)
    }

    /// The words over a field.
    pub(super) fn label(text: &str, cx: &App) -> AnyElement {
        let t = design::tokens(cx);
        div()
            .w_full()
            .min_w_0()
            .whitespace_normal()
            .sovra_text(TextRole::Detail, cx)
            .text_color(t.text_secondary)
            .child(shown(text.to_owned()))
            .into_any_element()
    }

    /// The words over a field that has to be filled in, with that said in
    /// amber at their end while it is not.
    pub(super) fn label_of_a_need(text: &str, is_empty: bool, cx: &App) -> AnyElement {
        let t = design::tokens(cx);
        h_flex()
            .w_full()
            .min_w_0()
            .items_start()
            .gap(t.space.small)
            .child(div().flex_1().min_w_0().child(Self::label(text, cx)))
            .when(is_empty, |row| {
                row.child(
                    div()
                        .flex_shrink_0()
                        .sovra_text(TextRole::Detail, cx)
                        .text_color(t.board.you)
                        .child("To fill in"),
                )
            })
            .into_any_element()
    }

    /// One quiet line under a field or over a few of them.
    pub(super) fn help(id: String, text: &str, cx: &App) -> AnyElement {
        let t = design::tokens(cx);
        let text = shown(text.to_owned());
        div()
            .id(SharedString::from(id))
            .test_support()
            .role(Role::Note)
            .aria_label(text.clone())
            .w_full()
            .min_w_0()
            .whitespace_normal()
            .sovra_text(TextRole::Detail, cx)
            .text_color(t.text_secondary)
            .child(text)
            .into_any_element()
    }

    /// A press among the fields: an icon and a few words, with no box round
    /// them. The words go on to a second line where one has no room.
    pub(super) fn quiet(
        id: impl Into<SharedString>,
        icon: IconName,
        words: impl Into<SharedString>,
        cx: &App,
    ) -> Button {
        design::quiet_button(id.into(), Some(icon), words, None, cx)
    }

    /// What a value is put in: the box round something to type, and round
    /// something to press that looks like one. `asks` marks one that has to
    /// be filled in.
    pub(super) fn frame(asks: bool, is_on: bool, cx: &App) -> gpui_kit::Div {
        let t = design::tokens(cx);
        let b = &t.board;
        h_flex()
            .w_full()
            .min_w_0()
            .min_h(b.field_height)
            .items_center()
            .rounded(b.field_radius)
            .border_1()
            .border_color(if is_on {
                b.accent
            } else if asks {
                b.you
            } else {
                b.wire_ink
            })
            .bg(b.canvas)
            .sovra_text(TextRole::Item, cx)
            .font_weight(FontWeight::NORMAL)
            .text_color(cx.theme().foreground)
    }

    /// The box for `field`, with `after` at its end.
    pub(super) fn boxed(
        &mut self,
        (field, name): (&FieldId, &str),
        input: &TextBox,
        asks: bool,
        after: Option<AnyElement>,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let t = design::tokens(cx);
        self.names.insert(self.key(field), name.to_owned());
        if self.first_box.is_none() {
            self.first_box = Some(input.clone());
        }
        let chips = match field {
            FieldId::Text(owner) => self.chips.get(owner).cloned().unwrap_or_default(),
            _ => written::Chips::default(),
        };
        Self::frame(asks, input.has_keyboard(window, cx), cx)
            .px(t.space.hair)
            .child(div().flex_1().min_w_0().child(input.draw(
                SharedString::from(field.dom()),
                SharedString::from(name.to_owned()),
                chips,
                cx,
            )))
            .children(after)
            .into_any_element()
    }

    /// A text box alone, with its accessible name.
    pub(super) fn text_box(
        &mut self,
        field: &FieldId,
        name: &str,
        accepted: &str,
        placeholder: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let input = self.field(field, accepted, placeholder, window, cx);
        self.boxed((field, name), &input, false, None, window, cx)
    }

    /// A text box with its label, one line of help, and what is said about
    /// it: a reason or a refusal.
    #[expect(
        clippy::too_many_arguments,
        reason = "one field: which, its three lines of words, and the two handles every draw has"
    )]
    pub(super) fn text_field(
        &mut self,
        field: &FieldId,
        label: &str,
        help: &str,
        accepted: &str,
        placeholder: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let input = self.text_box(field, label, accepted, placeholder, window, cx);
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.compact)
            .child(Self::label(label, cx))
            .child(input)
            .child(design::label_in_sight())
            .when(!help.is_empty(), |block| {
                block.child(Self::help(format!("{}-help", field.dom()), help, cx))
            })
            .children(self.field_notes(field, cx))
            .into_any_element()
    }

    /// One of the answers a person picks from.
    fn choice(id: SharedString, words: SharedString, current: bool, cx: &App) -> Button {
        let t = design::tokens(cx);
        let b = &t.board;
        gpui_kit::Styled::rounded(design::button(id, "", cx), b.tile_small_radius)
            .ghost()
            .w_full()
            .h_auto()
            .min_h(b.tile_small)
            .px(t.space.compact)
            .py(t.space.compact)
            .sovra_text(TextRole::Detail, cx)
            .font_weight(if current {
                FontWeight::MEDIUM
            } else {
                FontWeight::NORMAL
            })
            .text_color(if current {
                cx.theme().foreground
            } else {
                t.text_secondary
            })
            .when(current, |button| {
                button.bg(b.hover).shadow(b.card_shadow.clone())
            })
            .toggled(current)
            .accessibility_label(words.clone())
            .child(
                div()
                    .min_w_0()
                    .whitespace_normal()
                    .text_center()
                    .child(words),
            )
    }

    /// A row of choices of which one is chosen, as one control. Each is a
    /// button the Tab key reaches, and where they do not fit beside each
    /// other they go on in the next line.
    pub(super) fn choices<K: std::fmt::Display>(
        group: &str,
        label: &str,
        options: Vec<(K, String)>,
        chosen: Option<usize>,
        pick: &Pick,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let b = &t.board;
        let label = SharedString::from(label.to_owned());
        let name = if label.is_empty() {
            SharedString::from("Choose one")
        } else {
            label.clone()
        };
        let words: Vec<String> = options.iter().map(|(_, words)| words.clone()).collect();
        let in_a_row = design::choices_in_a_row(&words, b.fields_width);
        let mut answers = options
            .into_iter()
            .enumerate()
            .map(|(at, (key, words))| {
                let id = SharedString::from(format!("{group}-{key}"));
                let pick = pick.clone();
                Self::choice(id, words.into(), chosen == Some(at), cx)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        pick(this, at, window, cx);
                    }))
                    .map(design::in_sight)
                    .into_any_element()
            })
            .collect::<Vec<_>>()
            .into_iter();
        let rows: Vec<AnyElement> =
            (0..words.len().div_ceil(in_a_row))
                .map(|_| {
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .items_stretch()
                        .gap(t.space.hair)
                        .children(answers.by_ref().take(in_a_row).map(|answer| {
                            h_flex().flex_1().min_w_0().items_stretch().child(answer)
                        }))
                        .into_any_element()
                })
                .collect();
        v_flex()
            .id(SharedString::from(group.to_owned()))
            .test_support()
            .role(Role::RadioGroup)
            .aria_label(name)
            .w_full()
            .min_w_0()
            .gap(t.space.compact)
            .when(!label.is_empty(), |row| row.child(Self::label(&label, cx)))
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(t.space.hair)
                    .p(t.space.hair)
                    .rounded(b.field_radius)
                    .bg(b.canvas)
                    .border_1()
                    .border_color(b.line)
                    .children(rows),
            )
            .child(design::label_in_sight())
            .into_any_element()
    }

    // -----------------------------------------------------------------------
    // Text with values from earlier steps in it
    // -----------------------------------------------------------------------

    /// What things are called on the board of this workflow.
    pub(super) fn names(&self) -> Names<'_> {
        Names::new(&self.definition, self.apps.actions(), &self.zone)
    }

    /// The box for text that can hold values from earlier steps, and under it
    /// the way to put one in. `asks` marks one that has to be filled in.
    #[expect(
        clippy::too_many_arguments,
        reason = "one text: whose, its words and what it holds, and the two handles every draw has"
    )]
    pub(super) fn rich_text(
        &mut self,
        owner: &Owner,
        label: &str,
        template: &Template,
        placeholder: &str,
        asks: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let field = FieldId::Text(owner.clone());
        let accepted = written::written(template);
        // A chip can be in the box and not saved yet, or be typed back by Undo.
        let held = [
            Some(accepted.clone()),
            self.drafts
                .get(&self.key(&field))
                .map(|draft| draft.text.clone()),
            self.text_of(&field, cx),
        ];
        let all: String = held.into_iter().flatten().collect();
        let chips = {
            let names = self.names();
            written::chips_of(&written::read(&all), |reference| names.chip(reference))
        };
        self.chips.insert(owner.clone(), chips);
        let input = self.field(&field, &accepted, placeholder, window, cx);
        let empty = asks && input.text(cx).trim().is_empty();
        let framed = self.boxed((&field, label), &input, empty, None, window, cx);
        v_flex()
            .w_full()
            .min_w_0()
            .items_start()
            .gap(t.space.compact)
            .child(Self::label_of_a_need(label, empty, cx))
            .child(framed)
            .child(design::label_in_sight())
            .children(self.earlier_link(&Picker::Piece(owner.clone()), window, cx))
            .children(self.field_notes(&field, cx))
            .into_any_element()
    }

    /// **Use something from an earlier step**, and the list once it is
    /// pressed. `None` when no step before this one gives anything that fits.
    pub(super) fn earlier_link(
        &mut self,
        picker: &Picker,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let gives = self.earlier_values(picker);
        if gives.is_empty() {
            return None;
        }
        let t = design::tokens(cx);
        let open = self.picker.as_ref() == Some(picker);
        let toggles = picker.clone();
        Some(
            v_flex()
                .w_full()
                .min_w_0()
                .items_start()
                .gap(t.space.compact)
                .child(
                    Self::quiet(
                        format!("workflow-step-{}-add", picker.dom()),
                        if open {
                            IconName::Minus
                        } else {
                            IconName::Plus
                        },
                        "Use something from an earlier step",
                        cx,
                    )
                    .toggled(open)
                    .on_click(pressed_once(cx.listener(move |this, _, _, cx| {
                        let open = this.picker.as_ref() != Some(&toggles);
                        this.picker = open.then(|| toggles.clone());
                        this.opened = open.then(|| SOURCES.into());
                        cx.notify();
                    })))
                    .map(design::in_sight),
                )
                .children(open.then(|| {
                    div()
                        .relative()
                        .w_full()
                        .min_w_0()
                        .children(self.brought_into_sight(SOURCES, None, cx))
                        .child(self.source_list(&gives, window, cx))
                }))
                .into_any_element(),
        )
    }

    /// What earlier steps give that `picker` can use, step by step.
    fn earlier_values(&self, picker: &Picker) -> Vec<Gives> {
        let Some(user) = self.step_id() else {
            return Vec::new();
        };
        let shape;
        let (wanted, input) = match picker {
            Picker::Piece(Owner::Input(input)) => (Wanted::InText, Some(input.as_str())),
            Picker::Piece(Owner::Question | Owner::Message) => (Wanted::InText, None),
            Picker::Fill(input) => {
                shape = self
                    .the_do()
                    .ok()
                    .and_then(|step| self.spec_of(step)?.inputs.get(input))
                    .map_or(Shape::Text, |wanted| wanted.shape.clone());
                (Wanted::Fill(&shape), Some(input.as_str()))
            }
            Picker::LookAt => (Wanted::LookAt, None),
        };
        let names = self.names();
        earlier_results(&self.definition, self.apps.actions(), user, input, wanted)
            .into_iter()
            .filter_map(|earlier| {
                let step = self.definition.find(&earlier.step)?;
                let mut seen: BTreeMap<String, usize> = BTreeMap::new();
                let mut values: Vec<(Reference, Piece)> = Vec::new();
                for EarlierResult {
                    reference, words, ..
                } in earlier.fields.into_iter().filter(|field| field.offered)
                {
                    let chip = names.chip(&reference);
                    let Piece::Chip { words: called, hue } = chip else {
                        continue;
                    };
                    // Two parts of one answer that a chip calls the same are
                    // told apart by the longer words of the list.
                    let called = match seen.insert(called.clone(), values.len()) {
                        Some(_) => words,
                        None => called,
                    };
                    values.push((reference, Piece::Chip { words: called, hue }));
                }
                (!values.is_empty()).then(|| Gives {
                    step: earlier.step,
                    kind: CardKind::of(step),
                    app: match step {
                        Step::Do(step) => self.apps.app_of(&step.action),
                        Step::AskMeFirst(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_) => None,
                    },
                    title: names.title(step),
                    values,
                })
            })
            .collect()
    }

    // -----------------------------------------------------------------------
    // Choosing a value from an earlier step
    // -----------------------------------------------------------------------

    fn source_list(
        &mut self,
        gives: &[Gives],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        /// Past this many, a list can be searched.
        const MANY: usize = 8;
        let t = design::tokens(cx);
        let b = &t.board;
        let count: usize = gives.iter().map(|step| step.values.len()).sum();
        let search = (count > MANY).then(|| {
            let focused = self.first_box.take();
            let search = self.text_box(
                &FieldId::SourceSearch,
                "Find something from an earlier step",
                "",
                "Type to find",
                window,
                cx,
            );
            self.first_box = focused;
            search
        });
        let looked_for = self
            .text_of(&FieldId::SourceSearch, cx)
            .unwrap_or_default()
            .to_lowercase();
        let mut rows = Vec::new();
        // The nearest step comes first: it is the one a person thinks of.
        for step in gives.iter().rev() {
            let hue = step.kind.hue();
            let fits = |words: &str| {
                let hay = format!("{words} {}", step.title).to_lowercase();
                looked_for.split_whitespace().all(|word| hay.contains(word))
            };
            let values: Vec<AnyElement> = step
                .values
                .iter()
                .filter_map(|(reference, piece)| {
                    let Piece::Chip { words, .. } = piece else {
                        return None;
                    };
                    fits(words).then(|| {
                        let words = shown(words.clone());
                        let picked = reference.clone();
                        design::text_button(
                            SharedString::from(format!(
                                "workflow-step-source-{}-{}",
                                reference.step,
                                reference.field.join(".")
                            )),
                            "",
                            cx,
                        )
                        .mx_0()
                        .px_0()
                        .accessibility_label(SharedString::from(format!(
                            "{words}, from \u{201c}{}\u{201d}",
                            step.title
                        )))
                        .child(
                            look::chip(words, hue, cx)
                                .py(t.space.hair)
                                .px(t.space.small),
                        )
                        .on_click(pressed_once(cx.listener(move |this, _, window, cx| {
                            this.source_picked(&picked, window, cx);
                        })))
                        .map(design::in_sight)
                        .into_any_element()
                    })
                })
                .collect();
            if values.is_empty() {
                continue;
            }
            rows.push(
                h_flex()
                    .id(SharedString::from(format!(
                        "workflow-step-source-step-{}",
                        step.step
                    )))
                    .test_support()
                    .w_full()
                    .min_w_0()
                    .items_start()
                    .gap(t.space.small)
                    .child(look::tile(
                        &Face::of(step.kind, step.app.as_deref()),
                        hue,
                        TileSize::Small,
                        cx,
                    ))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(t.space.hair)
                            .child(Self::label(&step.title, cx))
                            .child(
                                h_flex()
                                    .w_full()
                                    .min_w_0()
                                    .flex_wrap()
                                    .gap(t.space.compact)
                                    .children(values),
                            ),
                    )
                    .into_any_element(),
            );
        }
        if rows.is_empty() {
            rows.push(Self::help(
                "workflow-step-sources-none".to_owned(),
                "Nothing matches. Try another word.",
                cx,
            ));
        }
        v_flex()
            .id(SOURCES)
            .test_support()
            .role(Role::ListBox)
            .aria_label("Something from an earlier step")
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .p(t.space.small)
            .rounded(b.field_radius)
            .border_1()
            .border_color(b.line)
            .bg(b.canvas)
            .children(search)
            .child(
                v_flex()
                    .id("workflow-step-sources-scroll")
                    .test_support()
                    .w_full()
                    .min_w_0()
                    .max_h(b.sources_height)
                    .overflow_y_scroll()
                    .gap(t.space.small)
                    .children(rows)
                    .map(|area| design::scrolls_before_its_page(&self.sources_scroll, area)),
            )
            .into_any_element()
    }

    /// A person picked a value from the list that is open.
    fn source_picked(
        &mut self,
        reference: &Reference,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(picker) = self.picker.take() else {
            return;
        };
        self.fields.remove(&FieldId::SourceSearch);
        match picker {
            Picker::Piece(owner) => {
                // It goes where the person was writing, and they go on after it.
                let field = FieldId::Text(owner);
                let chip = self.names().chip(reference);
                if let Some(TextBox::Rich(input)) =
                    self.fields.get(&field).map(|known| known.input.clone())
                {
                    written::put_in(&input, reference, &chip, window, cx);
                    self.commit(&field, cx);
                    input.update(cx, |input, cx| input.focus(window, cx));
                }
            }
            Picker::Fill(input) => {
                let part = self.subject_key();
                self.let_go(&part, &FieldId::Typed(input.clone()));
                let built = self.set_input(&input, Input::From(reference.clone()));
                self.send_or_say(&FieldId::How(input), built, cx);
            }
            Picker::LookAt => {
                self.save_rows(None, cx);
                let built = self.look_at(reference);
                self.send_or_say(&FieldId::LookAt, built, cx);
            }
        }
        cx.notify();
    }
}

/// An `id` for each row of a list that says what the row is, which its place does
/// not. The next row comes to the place of one that is taken out. By its place its
/// button would be the one that was just pressed and would still have the keyboard,
/// so that a second Enter takes it out as well. Of rows that hold the same, each
/// gets another `id` when one of them goes.
pub(super) fn own_ids<T: AsRef<str>>(
    kind: &str,
    rows: impl IntoIterator<Item = T>,
) -> Vec<SharedString> {
    let rows: Vec<T> = rows.into_iter().collect();
    let same = |among: &[T], row: &T| {
        among
            .iter()
            .filter(|other| other.as_ref() == row.as_ref())
            .count()
    };
    rows.iter()
        .enumerate()
        .map(|(at, row)| {
            let (before, all) = (same(&rows[..at], row), same(&rows, row));
            SharedString::from(format!("{kind} {before} of {all} {}", row.as_ref()))
        })
        .collect()
}
