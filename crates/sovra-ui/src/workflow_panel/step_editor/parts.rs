//! The pieces every part of the step editor is built from: a labelled text
//! box, a row of choices, text that holds earlier results, and the lists a
//! person picks an earlier result or an action from.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Selectable as _, button::ButtonVariants as _, h_flex, input::Input,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, Hsla, InteractiveElement as _, IntoElement, ParentElement, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, div,
};
use sovra_core::workflows::{
    EarlierStep, Part, Reference, Template, Wanted, earlier_results, pickable_actions, result_words,
};

use super::super::parts::shown;
use super::super::step_words::{NewStep, wrapping_button};
use super::{FieldId, Picker, StepEditor};
use crate::design::{self, SovraStyled as _, Surface, TextRole};

/// Which text that holds earlier results: an input of an action, a question,
/// or the message of a **Stop**.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(in super::super) enum Owner {
    Input(String),
    Question,
    Message,
}

impl Owner {
    pub(super) fn dom(&self) -> String {
        match self {
            Self::Input(input) => format!("text-{input}"),
            Self::Question => "question".to_owned(),
            Self::Message => "message".to_owned(),
        }
    }
}

/// One piece of text that holds earlier results, as the editor shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Piece {
    /// Words a person types. There is one before, between and after the
    /// earlier results, empty or not, so there is always somewhere to type.
    Words(String),
    /// An earlier result, shown as a chip.
    From(Reference),
}

/// `template` as the editor shows it: words, then an earlier result, then
/// words, and so on, starting and ending with words.
pub(super) fn pieces_of(template: &Template) -> Vec<Piece> {
    let mut pieces = vec![Piece::Words(String::new())];
    for part in &template.0 {
        match (part, pieces.last_mut()) {
            (Part::Text(text), Some(Piece::Words(words))) => words.push_str(text),
            (Part::Text(text), _) => pieces.push(Piece::Words(text.clone())),
            (Part::From(reference), _) => {
                pieces.push(Piece::From(reference.clone()));
                pieces.push(Piece::Words(String::new()));
            }
        }
    }
    pieces
}

/// The stored form of what the editor shows: empty words are left out.
pub(super) fn template_of(pieces: &[Piece]) -> Template {
    let mut parts: Vec<Part> = Vec::new();
    for piece in pieces {
        match (piece, parts.last_mut()) {
            (Piece::Words(words), _) if words.is_empty() => {}
            (Piece::Words(words), Some(Part::Text(text))) => text.push_str(words),
            (Piece::Words(words), _) => parts.push(Part::Text(words.clone())),
            (Piece::From(reference), _) => parts.push(Part::From(reference.clone())),
        }
    }
    Template(parts)
}

/// `template` with the earlier result at `chip` (counting results only) moved
/// one piece towards the start or the end, past the words or the result next
/// to it. `None` when it is already at that end.
pub(super) fn moved(template: &Template, chip: usize, earlier: bool) -> Option<Template> {
    let mut parts = template_of(&pieces_of(template)).0;
    let at = parts
        .iter()
        .enumerate()
        .filter(|(_, part)| matches!(part, Part::From(_)))
        .nth(chip)?
        .0;
    let to = if earlier {
        at.checked_sub(1)?
    } else {
        (at + 1 < parts.len()).then_some(at + 1)?
    };
    parts.swap(at, to);
    Some(template_of(&pieces_of(&Template(parts))))
}

/// `template` without the earlier result at `chip`.
pub(super) fn without(template: &Template, chip: usize) -> Template {
    let mut seen = 0;
    let parts = template
        .0
        .iter()
        .filter(|part| match part {
            Part::Text(_) => true,
            Part::From(_) => {
                seen += 1;
                seen - 1 != chip
            }
        })
        .cloned()
        .collect();
    template_of(&pieces_of(&Template(parts)))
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
        line.w_full()
            .min_w_0()
            .items_start()
            .gap(t.space.compact)
            .sovra_text(TextRole::Caption, cx)
            .text_color(t.text_secondary)
            .child(design::status_icon(icon, |icon| {
                icon.size(t.layout.icon_small)
                    .flex_shrink_0()
                    .text_color(ink.unwrap_or(t.text_secondary))
            }))
            .child(div().flex_1().min_w_0().whitespace_normal().child(text))
            .into_any_element()
    }

    /// A group of fields under a heading.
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
            .p(t.space.small)
            .rounded(t.radius.card)
            .sovra_surface(Surface::Matte, cx)
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .whitespace_normal()
                    .sovra_text(TextRole::SectionTitle, cx)
                    .child(title),
            )
    }

    /// The words over a field.
    pub(super) fn label(text: &str, cx: &App) -> AnyElement {
        div()
            .w_full()
            .min_w_0()
            .whitespace_normal()
            .sovra_text(TextRole::Body, cx)
            .font_weight(gpui_kit::FontWeight::MEDIUM)
            .child(shown(text.to_owned()))
            .into_any_element()
    }

    /// One line on what to give, under a field's label.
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
            .sovra_text(TextRole::Caption, cx)
            .text_color(t.text_secondary)
            .child(text)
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
        self.names.insert(self.key(field), name.to_owned());
        Input::new(&input)
            .id(SharedString::from(field.dom()))
            .aria_label(SharedString::from(name.to_owned()))
            .into_any_element()
    }

    /// A text box with its label, one line of help, and what is said about
    /// it: a reason, a refusal, that it is not saved yet.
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
            .gap(t.space.hair)
            .child(Self::label(label, cx))
            .when(!help.is_empty(), |block| {
                block.child(Self::help(format!("{}-help", field.dom()), help, cx))
            })
            .child(input)
            .child(design::label_in_sight())
            .children(self.field_notes(field, cx))
            .into_any_element()
    }

    /// A row of choices of which one is chosen. The chosen one has a tick as
    /// well as its look, and each is a button the Tab key reaches.
    pub(super) fn choices(
        group: &str,
        label: &str,
        options: Vec<Option2>,
        chosen: Option<usize>,
        pick: &Pick,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let label = SharedString::from(label.to_owned());
        v_flex()
            .id(SharedString::from(group.to_owned()))
            .test_support()
            .role(Role::RadioGroup)
            .aria_label(label.clone())
            .w_full()
            .min_w_0()
            .gap(t.space.hair)
            .when(!label.is_empty(), |row| row.child(Self::label(&label, cx)))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .gap(t.space.compact)
                    .children(options.into_iter().enumerate().map(|(at, (key, words))| {
                        let current = chosen == Some(at);
                        let pick = pick.clone();
                        let words = SharedString::from(words);
                        design::button(SharedString::from(format!("{group}-{key}")), "", cx)
                            .ghost()
                            .h_auto()
                            .justify_start()
                            .py(t.space.compact)
                            .when(current, |button| button.icon(IconName::Check))
                            .selected(current)
                            .toggled(current)
                            .accessibility_label(words.clone())
                            .child(div().min_w_0().whitespace_normal().child(words))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                pick(this, at, window, cx);
                            }))
                            .map(design::in_sight)
                    })),
            )
            .child(design::label_in_sight())
            .into_any_element()
    }

    // -----------------------------------------------------------------------
    // Text that holds earlier results
    // -----------------------------------------------------------------------

    /// Text with earlier results in it: a box for each run of words, and each
    /// earlier result as a chip that can be moved and taken out. `step` is
    /// the step the text belongs to.
    pub(super) fn text_with_results(
        &mut self,
        owner: &Owner,
        label: &str,
        template: &Template,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let w = t.workflow;
        let definition = self.definition.clone();
        let pieces = pieces_of(template);
        let chips = pieces
            .iter()
            .filter(|piece| matches!(piece, Piece::From(_)))
            .count();
        let mut rows = Vec::new();
        let (mut box_at, mut chip_at) = (0, 0);
        let own = own_ids(
            "piece",
            pieces.iter().filter_map(|piece| match piece {
                Piece::Words(_) => None,
                Piece::From(reference) => Some(shown(result_words(&definition, reference))),
            }),
        );
        for piece in &pieces {
            match piece {
                Piece::Words(words) => {
                    let field = FieldId::Words(owner.clone(), box_at);
                    let name = if chips == 0 {
                        label.to_owned()
                    } else {
                        format!("{label}: words, part {}", box_at + 1)
                    };
                    rows.push(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .gap(t.space.hair)
                            .child(self.text_box(&field, &name, words, "", window, cx))
                            .children(self.field_notes(&field, cx))
                            .into_any_element(),
                    );
                    box_at += 1;
                }
                Piece::From(reference) => {
                    let words = shown(result_words(&definition, reference));
                    let dom = format!("workflow-step-{}-piece-{chip_at}", owner.dom());
                    let at = chip_at;
                    let mover = |earlier: bool| {
                        let owner = owner.clone();
                        move |this: &mut Self,
                              _: &gpui_kit::ClickEvent,
                              _: &mut Window,
                              cx: &mut Context<Self>| {
                            let build = |this: &Self| this.piece_moved(&owner, at, earlier);
                            let field = FieldId::Pieces(owner.clone());
                            this.send_reshaping(&field, None, build, cx);
                        }
                    };
                    let remove_from = owner.clone();
                    let row = h_flex()
                        .id(SharedString::from(dom.clone()))
                        .test_support()
                        .role(Role::Group)
                        .aria_label(words.clone())
                        .w_full()
                        .min_w_0()
                        .flex_wrap()
                        .items_center()
                        .gap(t.space.compact)
                        .child(
                            h_flex()
                                .max_w_full()
                                .min_w_0()
                                .items_center()
                                .gap(t.space.hair)
                                .px(t.space.small)
                                .py(t.space.hair)
                                .rounded(t.radius.pill)
                                .border_1()
                                .border_color(cx.theme().border)
                                .sovra_surface(Surface::Subtle, cx)
                                .sovra_text(TextRole::Caption, cx)
                                .child(
                                    Icon::new(IconName::Link)
                                        .size(t.layout.icon_small)
                                        .flex_shrink_0(),
                                )
                                .child(div().min_w_0().whitespace_normal().child(words.clone())),
                        )
                        .child(
                            design::round_icon_button(
                                SharedString::from(format!("{dom}-earlier")),
                                w.plus,
                            )
                            .icon(IconName::ArrowUp)
                            .ghost()
                            .accessibility_label(SharedString::from(format!(
                                "Move {words} earlier in the text"
                            )))
                            .tooltip("Move earlier in the text")
                            .on_click(cx.listener(mover(true)))
                            .map(design::in_sight),
                        )
                        .child(
                            design::round_icon_button(
                                SharedString::from(format!("{dom}-later")),
                                w.plus,
                            )
                            .icon(IconName::ArrowDown)
                            .ghost()
                            .accessibility_label(SharedString::from(format!(
                                "Move {words} later in the text"
                            )))
                            .tooltip("Move later in the text")
                            .on_click(cx.listener(mover(false)))
                            .map(design::in_sight),
                        )
                        .child(
                            design::round_icon_button(
                                SharedString::from(format!("{dom}-remove")),
                                w.plus,
                            )
                            .icon(IconName::X)
                            .ghost()
                            .accessibility_label(SharedString::from(format!(
                                "Take {words} out of the text"
                            )))
                            .tooltip("Take out of the text")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let build = |this: &Self| this.piece_removed(&remove_from, at);
                                let field = FieldId::Pieces(remove_from.clone());
                                this.send_reshaping(&field, None, build, cx);
                            }))
                            .map(design::in_sight),
                        );
                    rows.push(
                        div()
                            .id(own[chip_at].clone())
                            .w_full()
                            .min_w_0()
                            .child(row)
                            .into_any_element(),
                    );
                    chip_at += 1;
                }
            }
        }
        let open = self.picker == Some(Picker::Piece(owner.clone()));
        let toggle = owner.clone();
        v_flex()
            .id(SharedString::from(format!("workflow-step-{}", owner.dom())))
            .test_support()
            .role(Role::Group)
            .aria_label(SharedString::from(label.to_owned()))
            .w_full()
            .min_w_0()
            .gap(t.space.compact)
            .children(rows)
            .child(
                h_flex().w_full().min_w_0().flex_wrap().child(
                    wrapping_button(
                        SharedString::from(format!("workflow-step-{}-add", owner.dom())),
                        IconName::Plus,
                        "Put in something from an earlier step",
                        cx,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let picker = Picker::Piece(toggle.clone());
                        this.picker = (this.picker.as_ref() != Some(&picker)).then_some(picker);
                        cx.notify();
                    }))
                    .map(design::in_sight),
                ),
            )
            .when(open, |block| {
                block.child(self.source_list(Wanted::InText, None, window, cx))
            })
            .children(self.field_notes(&FieldId::Pieces(owner.clone()), cx))
            .into_any_element()
    }

    // -----------------------------------------------------------------------
    // Choosing an earlier result
    // -----------------------------------------------------------------------

    /// What earlier steps give back that fits, to pick one from. It belongs
    /// to whichever list is open ([`Picker`]).
    pub(super) fn source_list(
        &mut self,
        wanted: Wanted<'_>,
        input: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let Some(user) = self.step_id().cloned() else {
            return div().into_any_element();
        };
        let mut steps: Vec<EarlierStep> =
            earlier_results(&self.definition, &self.catalogue, &user, input, wanted);
        for step in &mut steps {
            step.fields.retain(|field| field.offered);
        }
        steps.retain(|step| !step.fields.is_empty());
        let count: usize = steps.iter().map(|step| step.fields.len()).sum();
        let list = v_flex()
            .id("workflow-step-sources")
            .test_support()
            .role(Role::ListBox)
            .aria_label("Something from an earlier step")
            .w_full()
            .min_w_0()
            .gap(t.space.compact)
            .p(t.space.small)
            .rounded(t.radius.small)
            .border_1()
            .border_color(cx.theme().border);
        if steps.is_empty() {
            return list
                .child(Self::help(
                    "workflow-step-sources-none".to_owned(),
                    "No earlier step gives back anything that fits here. Only a step that has \
                     always run before this one can be used, so a step inside an If cannot.",
                    cx,
                ))
                .into_any_element();
        }
        // A long list can be searched.
        let search = (count > 8).then(|| {
            self.text_box(
                &FieldId::SourceSearch,
                "Find something from an earlier step",
                "",
                "Type to find",
                window,
                cx,
            )
        });
        let looked_for = self
            .text_of(&FieldId::SourceSearch, cx)
            .unwrap_or_default()
            .to_lowercase();
        let mut rows = Vec::new();
        for step in steps {
            let sentence = self
                .words
                .get(&step.step)
                .map(|(_, text)| text.clone())
                .unwrap_or_default();
            let fields: Vec<_> = step
                .fields
                .into_iter()
                .filter(|source| {
                    looked_for
                        .split_whitespace()
                        .all(|word| source.words.to_lowercase().contains(word))
                })
                .collect();
            if fields.is_empty() {
                continue;
            }
            rows.push(Self::help(
                format!("workflow-step-source-step-{}", step.step),
                &format!("Step {}. {sentence}", step.number),
                cx,
            ));
            for source in fields {
                let words = shown(source.words.clone());
                let reference = source.reference.clone();
                rows.push(
                    design::button(
                        SharedString::from(format!(
                            "workflow-step-source-{}-{}",
                            source.reference.step,
                            source.reference.field.join(".")
                        )),
                        "",
                        cx,
                    )
                    .ghost()
                    .w_full()
                    .h_auto()
                    .justify_start()
                    .py(t.space.compact)
                    .icon(IconName::Link)
                    .accessibility_label(words.clone())
                    .child(div().min_w_0().whitespace_normal().child(words))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.source_picked(&reference, cx);
                    }))
                    .map(design::in_sight)
                    .into_any_element(),
                );
            }
        }
        list.children(search)
            .child(
                v_flex()
                    .id("workflow-step-sources-scroll")
                    .w_full()
                    .min_w_0()
                    .max_h(t.workflow.picker_max_height)
                    .overflow_y_scroll()
                    .gap(t.space.hair)
                    .children(rows)
                    .map(|area| design::follows_keyboard(&self.sources_scroll, area)),
            )
            .into_any_element()
    }

    /// A person picked an earlier result from the list that is open.
    fn source_picked(&mut self, reference: &Reference, cx: &mut Context<Self>) {
        let Some(picker) = self.picker.take() else {
            return;
        };
        // The words typed so far come first: the result goes in after them.
        self.save_rows(None, cx);
        let (field, built) = match &picker {
            Picker::Fill(input) => (
                FieldId::How(input.clone()),
                self.input_from(input, reference),
            ),
            Picker::Piece(owner) => (
                FieldId::Pieces(owner.clone()),
                self.piece_added(owner, reference),
            ),
            Picker::LookAt => (FieldId::LookAt, self.look_at(reference)),
        };
        self.fields.remove(&FieldId::SourceSearch);
        self.send_or_say(&field, built, cx);
    }

    // -----------------------------------------------------------------------
    // Choosing what a step does
    // -----------------------------------------------------------------------

    /// The actions a person may pick, to choose one from. `others` adds the
    /// kinds of step that are not an action, for a new step.
    pub(super) fn action_list(
        &mut self,
        others: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let catalogue = self.catalogue.clone();
        let offered: Vec<_> = pickable_actions()
            .into_iter()
            .filter(|pick| {
                let name = pick.action.action_name();
                catalogue.get(&name).is_some() && !catalogue.is_undo_only(&name)
            })
            .collect();
        let search = (offered.len() > 6).then(|| {
            self.text_box(
                &FieldId::ActionSearch,
                "Find what the step should do",
                "",
                "Type to find, such as file or note",
                window,
                cx,
            )
        });
        let looked_for = self
            .text_of(&FieldId::ActionSearch, cx)
            .unwrap_or_default()
            .to_lowercase();
        let matches = |title: &str, description: &str| {
            let hay = format!("{title} {description}").to_lowercase();
            looked_for.split_whitespace().all(|word| hay.contains(word))
        };
        // What is called by the words that were typed comes before what only
        // mentions them.
        let mut mentions = Vec::new();
        let row = |id: String,
                   icon: IconName,
                   title: &str,
                   description: &str,
                   picked: NewStep,
                   cx: &mut Context<Self>| {
            let said = SharedString::from(format!("{title}. {description}"));
            design::button(SharedString::from(id), "", cx)
                .ghost()
                .w_full()
                .h_auto()
                .justify_start()
                .py(t.space.compact)
                .icon(icon)
                .accessibility_label(said)
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .whitespace_normal()
                                .font_weight(gpui_kit::FontWeight::MEDIUM)
                                .child(SharedString::from(title.to_owned())),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .whitespace_normal()
                                .sovra_text(TextRole::Caption, cx)
                                .text_color(t.text_secondary)
                                .child(SharedString::from(description.to_owned())),
                        ),
                )
                .on_click(cx.listener(move |this, _, _, cx| this.kind_picked(&picked, cx)))
                .map(design::in_sight)
                .into_any_element()
        };
        let mut rows = Vec::new();
        for pick in offered {
            if matches(pick.title, pick.description) {
                let list = if matches(pick.title, "") {
                    &mut rows
                } else {
                    &mut mentions
                };
                list.push(row(
                    format!("workflow-step-action-{}", pick.action.name()),
                    IconName::Play,
                    pick.title,
                    pick.description,
                    NewStep::Do(pick.action.action_name()),
                    cx,
                ));
            }
        }
        if others {
            for picked in NewStep::OTHERS {
                let kind = picked.kind();
                if matches(kind.title(), kind.about()) {
                    let list = if matches(kind.title(), "") {
                        &mut rows
                    } else {
                        &mut mentions
                    };
                    list.push(row(
                        format!("workflow-step-new-{}", kind.key()),
                        picked.icon(),
                        kind.title(),
                        kind.about(),
                        picked,
                        cx,
                    ));
                }
            }
        }
        rows.append(&mut mentions);
        if rows.is_empty() {
            rows.push(Self::help(
                "workflow-step-actions-none".to_owned(),
                "Nothing matches. Try another word.",
                cx,
            ));
        }
        v_flex()
            .id("workflow-step-actions")
            .test_support()
            .role(Role::ListBox)
            .aria_label("What the step can do")
            .w_full()
            .min_w_0()
            .gap(t.space.compact)
            .children(search)
            .child(
                v_flex()
                    .id("workflow-step-actions-scroll")
                    .w_full()
                    .min_w_0()
                    .when(!others, |list| {
                        list.max_h(t.workflow.picker_max_height).overflow_y_scroll()
                    })
                    .gap(t.space.hair)
                    .children(rows)
                    .map(|area| design::follows_keyboard(&self.actions_scroll, area)),
            )
            .into_any_element()
    }

    /// A person picked what a step does: for a new step that adds it, and
    /// for a step that is there it changes its action.
    fn kind_picked(&mut self, picked: &NewStep, cx: &mut Context<Self>) {
        self.fields.remove(&FieldId::ActionSearch);
        if self.step_id().is_none() {
            self.add(picked, cx);
            return;
        }
        self.choosing_action = false;
        if let NewStep::Do(action) = picked {
            self.save_rows(None, cx);
            let (built, notice) = self.action_changed(action);
            self.send_or_say(&FieldId::Action, built, cx);
            self.notice = notice.map(SharedString::from);
        }
        cx.notify();
    }

    /// The list a new step is chosen from.
    pub(super) fn new_step_chooser(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let list = self.action_list(true, window, cx);
        Self::section("workflow-step-new", "Choose what the new step does", cx)
            .children(self.field_notes(&FieldId::Action, cx))
            .child(list)
            .into_any_element()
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
