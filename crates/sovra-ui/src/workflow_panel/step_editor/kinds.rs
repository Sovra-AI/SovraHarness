//! What an open card shows for each kind of step: the few fields it is about,
//! and what is behind **More**.
//!
//! What a step has to be given, and what it was given, is always in sight.
//! What it can also be given, how long a question waits and what happens then,
//! a name and a note of the person's own are behind **More**.

use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, button::ButtonVariants as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, div,
};
use sovra_core::Timestamp;
use sovra_core::workflows::{
    ActionName, ActionSpec, AnswerWith, AskKind, AskStep, BuiltinAction, CallTest, ClockTime,
    Comparison, DoStep, Edit, EffectClass, FieldKind, FormField, IfStep, Input, InputSpec,
    OnExpiry, Piece, Shape, Step, StopStep, Value, WaitFor, WaitStep, Who, connected_tool,
};

use super::super::look;
use super::super::new_step::NEW_WAIT_MS;
use super::super::parts::shown;
use super::super::step_words::{SpanUnit, blank_question, guards_final, input_order, label_of};
use super::boxes::{Kept, is_a_folder, is_written, limit_of_its_own};
use super::edits::{COMPARE_WITH, compared_shape, text_given, value_text};
use super::parts::{Option2, Owner, own_ids, pick};
use super::{FieldId, FieldNames, Picker, StepEditor, StepEditorEvent};
use crate::design;

/// What a whole folder location looks like on this kind of computer.
const TYPED_FOLDER_HELP: &str = if cfg!(target_os = "windows") {
    "Type the whole location, such as C:\\Users\\Sam\\Documents\\Invoices, then press Enter."
} else if cfg!(target_os = "macos") {
    "Type the whole location, such as /Users/sam/Documents/Invoices, then press Enter."
} else {
    "Type the whole location, such as /home/sam/Documents/Invoices, then press Enter."
};
const VALUE_FIRST: &str =
    "One of the other values cannot be used yet. Put it right, or take it out first.";
const FOLDER_WINDOW_OPEN: &str =
    "The folder window is open. Choose the folder there, or close it first.";
const NOT_CHECKED_YET: &str = "Sovra goes by the name written here. It does not yet check that \
     the person answering is really them.";

/// What an open card shows: its own fields, and those behind **More**.
#[derive(Default)]
pub(super) struct Fields {
    pub(super) main: Vec<AnyElement>,
    pub(super) more: Vec<AnyElement>,
}

/// What a field of one of Sovra's own steps is called on its card, and what
/// stands in it while it is empty.
fn called(action: &ActionName, input: &str) -> Option<(&'static str, &'static str)> {
    match (BuiltinAction::named(action)?, input) {
        (BuiltinAction::ChatSay, "text") => Some(("What to say", "Write what Sovra should say")),
        (BuiltinAction::NotifyShow, "title") => Some(("Title", "A few words")),
        (BuiltinAction::NotifyShow, "text") => Some(("Message", "What it should tell you")),
        (BuiltinAction::NoteSave, "title") => Some(("Name of the note", "A few words")),
        (BuiltinAction::NoteSave, "text") => Some(("What to write", "What the note should say")),
        (BuiltinAction::AiAnswer, "question") => Some((
            "What the AI should do",
            "Such as: say which tasks are due this week",
        )),
        (BuiltinAction::AiAnswer | BuiltinAction::AiYesNo, "text") => Some((
            "What it reads",
            "Write a text, or use one from an earlier step",
        )),
        (BuiltinAction::AiYesNo, "question") => {
            Some(("What the AI decides", "Such as: is any of this urgent?"))
        }
        _ => None,
    }
}

/// The last part of a folder's location: what a person calls it.
fn folder_name(location: &str) -> &str {
    location
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .find(|part| !part.is_empty())
        .unwrap_or(location)
}

impl StepEditor {
    pub(super) fn step_fields(
        &mut self,
        step: &Step,
        more: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Fields {
        match step {
            Step::Do(step) => self.do_fields(step, more, window, cx),
            Step::AskMeFirst(step) => self.ask_fields(step, more, window, cx),
            Step::If(step) => self.if_fields(step, window, cx),
            Step::Wait(step) => self.wait_fields(step, more, window, cx),
            Step::Stop(step) => self.stop_fields(step, window, cx),
        }
    }

    /// A number and the unit it is in: a length of time.
    pub(super) fn span_field(
        &mut self,
        field: &FieldId,
        label: &str,
        help: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let unit = self.unit_now(field);
        let count = (self.span_now(field) / unit.ms()).to_string();
        let number = self.text_box(field, label, &count, "", window, cx);
        let chosen = SpanUnit::ALL.iter().position(|one| *one == unit);
        let of = field.clone();
        let units = Self::choices(
            &format!("{}-unit", field.dom()),
            "",
            SpanUnit::ALL
                .iter()
                .map(|unit| (unit.key(), unit.words().to_owned()))
                .collect(),
            chosen,
            &pick(move |this, at, _, cx| {
                let Some(unit) = SpanUnit::ALL.get(at).copied() else {
                    return;
                };
                this.units.insert(this.key(&of), unit);
                // The number now counts in the new unit, which is a change.
                if let Some(text) = this.text_of(&of, cx) {
                    let built = this.edits_for(&of, &text);
                    this.send_or_say(&of, built, cx);
                }
                cx.notify();
            }),
            cx,
        );
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.compact)
            .child(Self::label(label, cx))
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .items_center()
                    .gap(t.space.small)
                    .child(
                        div()
                            .w(t.board.count_width)
                            .max_w_full()
                            .flex_shrink_0()
                            .child(number),
                    )
                    .child(
                        div()
                            .flex_1()
                            .flex_basis(t.board.units_width)
                            .min_w_0()
                            .child(units),
                    ),
            )
            .child(design::label_in_sight())
            .when(!help.is_empty(), |block| {
                block.child(Self::help(format!("{}-help", field.dom()), help, cx))
            })
            .children(self.field_notes(field, cx))
            .into_any_element()
    }

    // -----------------------------------------------------------------------
    // Do
    // -----------------------------------------------------------------------

    fn do_fields(
        &mut self,
        step: &DoStep,
        more: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Fields {
        let catalogue = self.apps.actions().clone();
        let spec = catalogue.get(&step.action);
        // Something the action does not take has no field to say it beside.
        let names: FieldNames = spec
            .map(|spec| spec.inputs.keys().cloned().collect())
            .unwrap_or_default();
        let mut fields = Fields {
            main: self.top_notes(&names, cx),
            more: Vec::new(),
        };
        let in_an_app = connected_tool(&step.action).is_some();
        if in_an_app {
            fields.main.extend(self.in_its_way(&step.action, cx));
        }
        // A step whose app is not here, or that no longer does what it did, is
        // put right by choosing again. That is the first thing to do with it.
        let lost = spec.is_none();
        if lost {
            fields
                .main
                .extend(self.what_it_does(&step.action, window, cx));
        }
        if let Some(spec) = spec {
            let order = input_order(spec);
            let (first, later): (Vec<&String>, Vec<&String>) =
                order.into_iter().partition(|name| {
                    spec.inputs.get(*name).is_some_and(|input| input.required)
                        || step.inputs.contains_key(*name)
                        || self.has_words_about(name)
                        || !self.findings_beside(name, &names).is_empty()
                });
            for name in first {
                let field = self.input_of(step, spec, name, &names, window, cx);
                fields.main.extend(field);
            }
            // With nothing to fill in, what can be set is worth seeing at once.
            let nothing_else = fields.main.is_empty();
            for name in later {
                if !more && !nothing_else {
                    break;
                }
                let field = self.input_of(step, spec, name, &names, window, cx);
                if nothing_else {
                    fields.main.extend(field);
                } else {
                    fields.more.extend(field);
                }
            }
        }
        // Something the step is given that its action does not take.
        for name in step.inputs.keys() {
            if spec.is_some_and(|spec| spec.inputs.contains_key(name)) {
                continue;
            }
            let of = name.clone();
            fields.main.push(
                Self::section(
                    &format!("workflow-step-part-{name}"),
                    &label_of(name, ""),
                    cx,
                )
                .child(Self::help(
                    format!("workflow-step-extra-{name}"),
                    "This step is given this, and what it does now has no use for it.",
                    cx,
                ))
                .child(
                    Self::quiet(
                        format!("workflow-step-clear-{name}"),
                        IconName::X,
                        "Take it away",
                        cx,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let built = this.clear_input(&of);
                        this.send_or_say(&FieldId::How(of.clone()), built, cx);
                    }))
                    .map(design::in_sight),
                )
                .children(self.field_notes(&FieldId::How(name.clone()), cx))
                .into_any_element(),
            );
        }
        if more {
            for (name, input) in &step.inputs {
                if let Input::Blank { ask } = input {
                    let label = spec
                        .and_then(|spec| spec.inputs.get(name))
                        .map_or_else(|| label_of(name, ""), |input| label_of(name, &input.label));
                    fields.more.push(self.text_field(
                        &FieldId::Ask(name.clone()),
                        &format!("How Sovra asks you for \u{201c}{label}\u{201d}"),
                        "",
                        ask,
                        &blank_question(name, spec),
                        window,
                        cx,
                    ));
                }
            }
            if !lost {
                fields
                    .more
                    .extend(self.what_it_does(&step.action, window, cx));
            }
        }
        fields
    }

    /// One input of the step shown, when its action takes it.
    fn input_of(
        &mut self,
        step: &DoStep,
        spec: &ActionSpec,
        name: &str,
        names: &FieldNames,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let wanted = spec.inputs.get(name)?;
        let given = step.inputs.get(name);
        let friendly = called(&step.action, name);
        let label = friendly.map_or_else(
            || label_of(name, &wanted.label),
            |(label, _)| label.to_owned(),
        );
        let blank = matches!(given, Some(Input::Blank { .. }) | None);
        // A question of its own, by Sovra's helper or by the person, says what
        // is wanted better than anything else.
        let asked = match given {
            Some(Input::Blank { ask })
                if !ask.trim().is_empty() && *ask != blank_question(name, Some(spec)) =>
            {
                Some(shown(ask.trim().to_owned()).to_string())
            }
            Some(_) | None => None,
        };
        let hint = asked
            .clone()
            .or_else(|| friendly.map(|(_, hint)| hint.to_owned()))
            .unwrap_or_default();
        let needs = wanted.required && blank;
        let mut block = Self::group(&format!("workflow-step-part-{name}"), &label, cx);
        block = if is_a_folder(wanted) {
            block.child(self.folder_field(step, name, &label, given, needs, window, cx))
        } else if is_written(wanted) {
            let text = text_given(given);
            let owner = Owner::Input(name.to_owned());
            block.child(self.rich_text(&owner, &label, &text, &hint, needs, window, cx))
        } else {
            block.children(self.plain_input(step, name, &label, wanted, &hint, window, cx))
        };
        if let Some((file, folder)) =
            BuiltinAction::named(&spec.name).and_then(BuiltinAction::file_and_folder)
            && file == name
        {
            let asks = StepEditorEvent::PickFile {
                step: step.id.clone(),
                folder: folder.to_owned(),
                file: file.to_owned(),
            };
            block = block.child(
                Self::quiet(
                    "workflow-step-choose-file",
                    IconName::File,
                    "Choose a file\u{2026}",
                    cx,
                )
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(asks.clone())))
                .map(design::in_sight),
            );
        }
        // What is wanted is said until it is there.
        if blank && friendly.is_none() && asked.is_none() && !wanted.help.is_empty() {
            block = block.child(Self::help(
                format!("workflow-step-part-{name}-help"),
                &wanted.help,
                cx,
            ));
        }
        let stricter = spec.stricter.iter().any(|case| {
            case.class == EffectClass::Final
                && matches!(
                    &case.when,
                    CallTest::InputIs { input, value }
                        if input == name && *value == Value::YesNo(true)
                )
        });
        if stricter {
            block = block.child(Self::help(
                format!("workflow-step-part-{name}-stricter"),
                "A yes cannot be undone, so Sovra then asks for your go-ahead right before this \
                 step.",
                cx,
            ));
        }
        let beside: Vec<AnyElement> = self
            .findings_beside(name, names)
            .into_iter()
            .enumerate()
            .map(|(at, finding)| {
                self.finding_line(
                    &format!("workflow-step-part-{name}-finding-{at}"),
                    finding,
                    cx,
                )
            })
            .collect();
        Some(
            block
                .children(beside)
                .children(self.field_notes(&FieldId::How(name.to_owned()), cx))
                .child(design::label_in_sight())
                .into_any_element(),
        )
    }

    /// The change after which `input` is given nothing: a blank where it has to
    /// be given something, and nothing at all where it does not.
    pub(super) fn emptied(&self, input: &str) -> Result<Vec<Edit>, String> {
        let step = self.the_do()?;
        let spec = self.spec_of(step);
        let required = spec
            .and_then(|spec| spec.inputs.get(input))
            .is_some_and(|wanted| wanted.required);
        if required {
            if matches!(step.inputs.get(input), Some(Input::Blank { .. })) {
                return Ok(Vec::new());
            }
            let ask = blank_question(input, spec);
            self.set_input(input, Input::Blank { ask })
        } else {
            self.clear_input(input)
        }
    }

    /// The values a chip stands for, in a box of their own, with the way to
    /// take them out: for an input that is given one whole.
    fn given_from(name: &str, label: &str, pieces: &[Piece], cx: &mut Context<Self>) -> AnyElement {
        let t = design::tokens(cx);
        let of = name.to_owned();
        let words = shown(sovra_core::workflows::line_words(pieces));
        Self::frame(false, false, cx)
            .id(SharedString::from(format!("workflow-step-from-{name}")))
            .test_support()
            .role(Role::Note)
            .aria_label(SharedString::from(format!("{label}: {words}")))
            .pl(t.space.small)
            .pr(t.space.compact)
            .gap(t.space.small)
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .flex_wrap()
                    .children(look::line(pieces, cx)),
            )
            .child(
                design::quiet_icon_button(
                    SharedString::from(format!("workflow-step-clear-{name}")),
                    IconName::X,
                    format!("Take {words} out"),
                    cx,
                )
                .flex_shrink_0()
                .on_click(cx.listener(move |this, _, _, cx| {
                    let built = this.emptied(&of);
                    this.send_or_say(&FieldId::How(of.clone()), built, cx);
                }))
                .map(design::in_sight),
            )
            .into_any_element()
    }

    /// The pieces of a template or a whole value, as chips and words.
    fn pieces(&self, given: &Input) -> Option<Vec<Piece>> {
        use sovra_core::workflows::Part;
        let names = self.names();
        match given {
            Input::From(reference) => Some(vec![names.chip(reference)]),
            Input::Template(template) => Some(
                template
                    .0
                    .iter()
                    .map(|part| match part {
                        Part::Text(words) => Piece::Words(words.clone()),
                        Part::From(reference) => names.chip(reference),
                    })
                    .collect(),
            ),
            Input::Value(_) | Input::Blank { .. } => None,
        }
    }

    /// An input that is no text to write in: one of a few, a yes or a no, a
    /// number, a list, or a place written here.
    #[expect(
        clippy::too_many_arguments,
        reason = "one input of one step: the step, the input and what its action says of it"
    )]
    fn plain_input(
        &mut self,
        step: &DoStep,
        name: &str,
        label: &str,
        wanted: &InputSpec,
        hint: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let given = step.inputs.get(name);
        let mut parts = Vec::new();
        let from_a_step = wanted.place.is_none();
        let picker = Picker::Fill(name.to_owned());
        let empty = wanted.required && matches!(given, Some(Input::Blank { .. }) | None);
        if let Some(pieces) = given.and_then(|given| self.pieces(given)) {
            parts.push(Self::label(label, cx));
            parts.push(Self::given_from(name, label, &pieces, cx));
            if from_a_step {
                parts.extend(self.earlier_link(&picker, window, cx));
            }
            return parts;
        }
        let typed = match &wanted.shape {
            Shape::Text | Shape::Number | Shape::YesNo => true,
            Shape::List(of) => **of == Shape::Text,
            Shape::Record(_) => false,
        };
        parts.push(Self::label_of_a_need(label, empty, cx));
        if !wanted.choices.is_empty() {
            let chosen = match given {
                Some(Input::Value(Value::Text(text))) => {
                    wanted.choices.iter().position(|choice| choice == text)
                }
                Some(_) | None => None,
            };
            let (of, choices) = (name.to_owned(), wanted.choices.clone());
            parts.push(Self::choices(
                &format!("workflow-step-choice-of-{name}"),
                "",
                wanted
                    .choices
                    .iter()
                    .enumerate()
                    .map(|(at, choice)| (at, shown(choice.clone()).to_string()))
                    .collect(),
                chosen,
                &pick(move |this, at, _, cx| {
                    let Some(choice) = choices.get(at) else {
                        return;
                    };
                    let built = this.set_input(&of, Input::Value(Value::text(choice.as_str())));
                    this.send_or_say(&FieldId::How(of.clone()), built, cx);
                }),
                cx,
            ));
        } else if wanted.shape == Shape::YesNo {
            let of = name.to_owned();
            let chosen = match given {
                Some(Input::Value(Value::YesNo(yes))) => Some(usize::from(!*yes)),
                Some(_) | None => None,
            };
            parts.push(Self::choices(
                &format!("workflow-step-yes-no-{name}"),
                "",
                vec![("yes", "Yes".to_owned()), ("no", "No".to_owned())],
                chosen,
                &pick(move |this, at, _, cx| {
                    let built = this.set_input(&of, Input::Value(Value::YesNo(at == 0)));
                    this.send_or_say(&FieldId::How(of.clone()), built, cx);
                }),
                cx,
            ));
        } else if typed {
            let accepted = match given {
                Some(Input::Value(value)) => value_text(value),
                Some(Input::From(_) | Input::Template(_) | Input::Blank { .. }) | None => {
                    String::new()
                }
            };
            let field = FieldId::Typed(name.to_owned());
            let several = matches!(wanted.shape, Shape::List(_));
            let hint = if several && hint.is_empty() {
                "One on each line"
            } else {
                hint
            };
            let input = self.field(&field, &accepted, hint, window, cx);
            let still = empty && input.text(cx).trim().is_empty();
            parts.push(self.boxed((&field, label), &input, still, None, window, cx));
            parts.extend(self.field_notes(&field, cx));
        } else if !from_a_step {
            parts.push(Self::help(
                format!("workflow-step-part-{name}-why"),
                "This cannot be typed here. Say it to Sovra in the chat.",
                cx,
            ));
        }
        // What was chosen can be taken back where nothing has to be given.
        if !wanted.required
            && given.is_some()
            && (wanted.shape == Shape::YesNo || !wanted.choices.is_empty())
        {
            let of = name.to_owned();
            parts.push(
                Self::quiet(
                    format!("workflow-step-clear-{name}"),
                    IconName::X,
                    "Say nothing about it",
                    cx,
                )
                .accessibility_label(SharedString::from(format!("Clear {label}")))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let built = this.clear_input(&of);
                    this.send_or_say(&FieldId::How(of.clone()), built, cx);
                }))
                .map(design::in_sight)
                .into_any_element(),
            );
        }
        if from_a_step {
            parts.extend(self.earlier_link(&picker, window, cx));
        }
        parts
    }

    /// The folder a step works in: one row to press, and what is said about
    /// the folder that was chosen.
    #[expect(
        clippy::too_many_arguments,
        reason = "one input of one step: the step, the input and what its action says of it"
    )]
    fn folder_field(
        &mut self,
        step: &DoStep,
        name: &str,
        label: &str,
        given: Option<&Input>,
        needs: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let b = t.board.clone();
        let location = match given {
            Some(Input::Value(Value::Text(location))) => Some(location.clone()),
            Some(Input::Value(_) | Input::From(_) | Input::Template(_) | Input::Blank { .. })
            | None => None,
        };
        let asks = StepEditorEvent::PickFolder {
            step: step.id.clone(),
            input: name.to_owned(),
        };
        let said = location.as_deref().map_or_else(
            || SharedString::from("Choose a folder\u{2026}"),
            |location| shown(folder_name(location).to_owned()),
        );
        let whole = location
            .as_deref()
            .map_or_else(|| SharedString::from("none yet"), |at| shown(at.to_owned()));
        let mut block = v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.compact)
            .child(Self::label_of_a_need(label, needs, cx))
            .child(
                gpui_kit::Styled::rounded(
                    design::button(
                        SharedString::from(format!("workflow-step-choose-{name}")),
                        "",
                        cx,
                    ),
                    b.field_radius,
                )
                .ghost()
                .w_full()
                .h_auto()
                .min_h(b.field_height)
                .px(t.space.small)
                .py(t.space.compact)
                .justify_start()
                .border_1()
                .border_color(if needs { b.you } else { b.wire_ink })
                .bg(b.canvas)
                .accessibility_label(SharedString::from(format!(
                    "{label}: {whole}. Choose a folder"
                )))
                .child(
                    Icon::new(IconName::FolderOpen)
                        .size(b.icon)
                        .flex_shrink_0()
                        .text_color(b.kinds.file.ink),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .items_start()
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .truncate()
                                .text_left()
                                .font_weight(gpui_kit::FontWeight::NORMAL)
                                .child(said),
                        )
                        .children(location.is_some().then(|| {
                            use crate::design::{SovraStyled as _, TextRole};
                            div()
                                .w_full()
                                .min_w_0()
                                .truncate()
                                .text_left()
                                .sovra_text(TextRole::Caption, cx)
                                .text_color(t.text_secondary)
                                .child(whole.clone())
                        })),
                )
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(asks.clone())))
                .map(design::in_sight),
            )
            .child(design::label_in_sight());
        if matches!(given, Some(Input::From(_) | Input::Template(_))) {
            block = block.child(Self::line(
                format!("workflow-step-folder-{name}"),
                IconName::CircleAlert,
                Some(b.you),
                "An earlier step gives this folder now. A folder has to be chosen here, so that \
                 you see exactly where this workflow reaches."
                    .to_owned(),
                Role::Note,
                cx,
            ));
        }
        if self.folder_window_open() {
            block = block.child(Self::line(
                format!("workflow-step-folder-{name}-window"),
                IconName::FolderOpen,
                None,
                FOLDER_WINDOW_OPEN.to_owned(),
                Role::Status,
                cx,
            ));
        }
        if self.looks_at_folder(name) {
            block = block.child(Self::line(
                format!("workflow-step-folder-{name}-looking"),
                IconName::LoaderCircle,
                None,
                "Looking at that folder\u{2026}".to_owned(),
                Role::Status,
                cx,
            ));
        }
        if self.types_folder(name) {
            // Only once the folder window could not open: the location is
            // typed in full, and checked the way a chosen one is.
            block = block.child(self.text_field(
                &FieldId::Folder(name.to_owned()),
                "Where the folder is",
                TYPED_FOLDER_HELP,
                location.as_deref().unwrap_or_default(),
                "",
                window,
                cx,
            ));
        }
        block.into_any_element()
    }

    // -----------------------------------------------------------------------
    // Ask me
    // -----------------------------------------------------------------------

    fn ask_fields(
        &mut self,
        step: &AskStep,
        more: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Fields {
        let mut fields = Fields {
            main: self.top_notes(&FieldNames::new(), cx),
            more: Vec::new(),
        };
        let guards = guards_final(&self.definition, self.apps.actions(), &step.id);
        let question = self.rich_text(
            &Owner::Question,
            "What to ask",
            &step.question,
            "Write the question",
            true,
            window,
            cx,
        );
        fields.main.push(question);

        let with = self
            .definition
            .answered_with(&step.id)
            .unwrap_or(AnswerWith::GoAhead);
        let mut answer = Self::group("workflow-step-answer-part", "The answer", cx);
        if !guards || with != AnswerWith::GoAhead {
            let offered: Vec<AnswerWith> = AnswerWith::ALL
                .into_iter()
                .filter(|one| !guards || *one == AnswerWith::GoAhead || *one == with)
                .collect();
            let key = |with: AnswerWith| match with {
                AnswerWith::YesOrNo => "yes-no",
                AnswerWith::OwnWords => "words",
                AnswerWith::Choice => "one-of",
                AnswerWith::GoAhead => "go-ahead",
            };
            answer = answer.child(Self::choices(
                "workflow-step-answer",
                "You answer with",
                offered
                    .iter()
                    .map(|one| (key(*one), one.words().to_owned()))
                    .collect(),
                offered.iter().position(|one| *one == with),
                &pick(move |this, at, _, cx| {
                    let Some(with) = offered.get(at).copied() else {
                        return;
                    };
                    let build = |this: &Self| {
                        let step = this.the_step()?;
                        Ok(this.ahead.answer_with(step.id(), with))
                    };
                    this.send_reshaping(&FieldId::AnswerKind, None, build, cx);
                }),
                cx,
            ));
        }
        match with {
            AnswerWith::GoAhead => {
                let says = if guards {
                    "The next step cannot be undone, so it waits for your go-ahead. A no ends the \
                     workflow here."
                } else {
                    "You press Go ahead and it goes on. A no ends the workflow here."
                };
                answer = answer.child(Self::help("workflow-step-answer-says".to_owned(), says, cx));
            }
            AnswerWith::Choice => answer = answer.children(self.choice_rows(step, window, cx)),
            AnswerWith::YesOrNo | AnswerWith::OwnWords => {}
        }
        if let AskKind::Form { fields: details } = &step.answer {
            // One box to write in says enough by itself.
            let plain = matches!(details.as_slice(), [only] if only.kind == FieldKind::Text);
            let rows = (!plain || more).then(|| self.detail_rows(details, window, cx));
            if plain {
                fields.more.extend(rows);
            } else {
                answer = answer.children(rows);
            }
        }
        fields.main.push(
            answer
                .children(self.field_notes(&FieldId::AnswerKind, cx))
                .into_any_element(),
        );
        if more {
            let who = self.who_answers(step, window, cx);
            fields.more.push(who);
            let waits = self.how_long_it_waits(step, guards, with, window, cx);
            fields.more.push(waits);
        }
        fields
    }

    /// The answers a person can choose between, each in a box of its own.
    fn choice_rows(
        &mut self,
        step: &AskStep,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let AskKind::Choice { options } = &step.answer else {
            return Vec::new();
        };
        let mut rows = Vec::new();
        let own = own_ids("choice", options);
        for (at, option) in options.iter().enumerate() {
            let field = FieldId::Choice(at);
            let remove = design::quiet_icon_button(
                ("workflow-step-choice-remove", at),
                IconName::X,
                format!(
                    "Take out {}",
                    if option.is_empty() {
                        "this choice"
                    } else {
                        option
                    }
                ),
                cx,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                let build = |this: &Self| {
                    this.with_ask(|ask| {
                        if let AskKind::Choice { options } = &mut ask.answer
                            && at < options.len()
                        {
                            options.remove(at);
                        }
                        Ok(())
                    })
                };
                this.send_reshaping(&FieldId::AnswerKind, Some(&FieldId::Choice(at)), build, cx);
            }))
            .map(design::in_sight);
            let name = format!("Choice {}", at + 1);
            let input = self.field(&field, option, "Write an answer", window, cx);
            let after = div()
                .id(own[at].clone())
                .flex_shrink_0()
                .child(remove)
                .into_any_element();
            rows.push(self.boxed((&field, &name), &input, false, Some(after), window, cx));
            rows.extend(self.field_notes(&field, cx));
        }
        rows.push(
            Self::quiet(
                "workflow-step-choice-add",
                IconName::Plus,
                "Add a choice",
                cx,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.save_rows(None, cx);
                let built = this.with_ask(|ask| {
                    if let AskKind::Choice { options } = &mut ask.answer {
                        options.push(format!("Choice {}", options.len() + 1));
                    }
                    Ok(())
                });
                this.send_or_say(&FieldId::AnswerKind, built, cx);
            }))
            .map(design::in_sight)
            .into_any_element(),
        );
        rows
    }

    /// The boxes a person fills in to answer: what each asks for, and whether
    /// it takes words, a number or a yes or no.
    fn detail_rows(
        &mut self,
        details: &[FormField],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        const KINDS: [FieldKind; 3] = [FieldKind::Text, FieldKind::Number, FieldKind::YesNo];
        let mut block = Self::section("workflow-step-details", "What you fill in", cx);
        let own = own_ids("detail", details.iter().map(|field| &field.name));
        for (at, detail) in details.iter().enumerate() {
            let field = FieldId::FormLabel(at);
            let remove = design::quiet_icon_button(
                ("workflow-step-detail-remove", at),
                IconName::X,
                format!("Take out {}", detail.label),
                cx,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                let build = |this: &Self| {
                    this.with_ask(|ask| {
                        if let AskKind::Form { fields } = &mut ask.answer
                            && at < fields.len()
                        {
                            fields.remove(at);
                        }
                        Ok(())
                    })
                };
                // What is typed in it goes with it.
                let gone = FieldId::FormLabel(at);
                this.send_reshaping(&FieldId::AnswerKind, Some(&gone), build, cx);
            }))
            .map(design::in_sight);
            let name = format!("Detail {}: what it asks for", at + 1);
            let input = self.field(&field, &detail.label, "What to ask for", window, cx);
            let after = (details.len() > 1).then(|| {
                div()
                    .id(own[at].clone())
                    .flex_shrink_0()
                    .child(remove)
                    .into_any_element()
            });
            let framed = self.boxed((&field, &name), &input, false, after, window, cx);
            let kind = Self::choices(
                &format!("workflow-step-detail-kind-{at}"),
                "",
                vec![
                    ("text", "Words".to_owned()),
                    ("number", "A number".to_owned()),
                    ("yes-no", "Yes or no".to_owned()),
                ],
                KINDS.iter().position(|kind| *kind == detail.kind),
                &pick(move |this, picked, _, cx| {
                    let built = this.with_ask(|ask| {
                        if let AskKind::Form { fields } = &mut ask.answer
                            && let (Some(detail), Some(kind)) =
                                (fields.get_mut(at), KINDS.get(picked))
                        {
                            detail.kind = *kind;
                        }
                        Ok(())
                    });
                    this.send_or_say(&FieldId::AnswerKind, built, cx);
                }),
                cx,
            );
            block = block
                .child(framed)
                .children(self.field_notes(&field, cx))
                .child(kind);
        }
        block
            .child(
                Self::quiet(
                    "workflow-step-detail-add",
                    IconName::Plus,
                    "Ask for one more thing",
                    cx,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.save_rows(None, cx);
                    let built = this.with_ask(|ask| {
                        if let AskKind::Form { fields } = &mut ask.answer {
                            let next = FormField::one_more(fields);
                            fields.push(next);
                        }
                        Ok(())
                    });
                    this.send_or_say(&FieldId::AnswerKind, built, cx);
                }))
                .map(design::in_sight),
            )
            .into_any_element()
    }

    fn who_answers(
        &mut self,
        step: &AskStep,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let named = match step.who.as_slice() {
            [Who::Me] | [] => None,
            [Who::Person { name }, ..] => Some(name.clone()),
            [Who::Me, ..] => Some(String::new()),
        };
        let mut who =
            Self::group("workflow-step-who-part", "Who may answer", cx).child(Self::choices(
                "workflow-step-who",
                "Who answers",
                vec![
                    ("me", "Me".to_owned()),
                    ("someone", "Someone I name".to_owned()),
                ],
                Some(usize::from(named.is_some())),
                &pick(|this, at, _, cx| {
                    let built = this.with_ask(|ask| {
                        let me = ask.who == [Who::Me];
                        match (at, me) {
                            (0, false) => ask.who = vec![Who::Me],
                            (1, true) => {
                                ask.who = vec![Who::Person {
                                    name: String::new(),
                                }];
                            }
                            _ => {}
                        }
                        Ok(())
                    });
                    this.send_or_say(&FieldId::Who, built, cx);
                }),
                cx,
            ));
        if step.who.len() > 1 {
            let names: Vec<&str> = step.who.iter().map(Who::words).collect();
            who = who.child(Self::help(
                "workflow-step-who-several".to_owned(),
                &format!(
                    "Now it can be answered by {}. Choosing above replaces them all.",
                    names.join(", ")
                ),
                cx,
            ));
        }
        if let Some(name) = named {
            who = who.child(self.text_field(
                &FieldId::WhoName,
                "Their name",
                NOT_CHECKED_YET,
                &name,
                "",
                window,
                cx,
            ));
        }
        who.children(self.field_notes(&FieldId::Who, cx))
            .into_any_element()
    }

    /// How long a question waits for its answer, and what happens then.
    fn how_long_it_waits(
        &mut self,
        step: &AskStep,
        guards: bool,
        with: AnswerWith,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let waits = self.span_field(&FieldId::Expires, "Wait for an answer for", "", window, cx);
        let mut ways: Vec<(Option2, u8)> = vec![(("stop", "Stop".to_owned()), 0)];
        // With two paths there is none to take without an answer.
        if !guards && with != AnswerWith::YesOrNo {
            ways.push((("carry-on", "Go on without it".to_owned()), 1));
        }
        ways.push((("someone-else", "Ask someone else".to_owned()), 2));
        let now = match step.on_expiry {
            OnExpiry::Refuse => 0,
            OnExpiry::Skip => 1,
            OnExpiry::AskSomeoneElse { .. } => 2,
        };
        let codes: Vec<u8> = ways.iter().map(|(_, code)| *code).collect();
        let mut block = Self::group("workflow-step-waits-part", "How long it waits", cx)
            .child(waits)
            .child(Self::choices(
                "workflow-step-expiry",
                "When nobody answers in time",
                ways.into_iter().map(|(option, _)| option).collect(),
                codes.iter().position(|code| *code == now),
                &pick(move |this, at, _, cx| {
                    let code = codes.get(at).copied().unwrap_or(0);
                    let built = this.with_ask(|ask| {
                        ask.on_expiry = match (code, &ask.on_expiry) {
                            (0, _) => OnExpiry::Refuse,
                            (1, _) => OnExpiry::Skip,
                            (_, OnExpiry::AskSomeoneElse { .. }) => return Ok(()),
                            _ => OnExpiry::AskSomeoneElse {
                                who: vec![Who::Person {
                                    name: String::new(),
                                }],
                                expires_after_ms: ask.expires_after_ms,
                            },
                        };
                        Ok(())
                    });
                    this.send_or_say(&FieldId::Expiry, built, cx);
                }),
                cx,
            ));
        if guards {
            block = block.child(Self::help(
                "workflow-step-expiry-locked".to_owned(),
                "The next step cannot be undone, so silence never lets it through.",
                cx,
            ));
        }
        if let OnExpiry::AskSomeoneElse { who, .. } = &step.on_expiry {
            let name = match who.first() {
                Some(Who::Person { name }) => name.clone(),
                Some(Who::Me) | None => String::new(),
            };
            block = block
                .child(self.text_field(
                    &FieldId::ElseName,
                    "Who to ask instead",
                    NOT_CHECKED_YET,
                    &name,
                    "",
                    window,
                    cx,
                ))
                .child(self.span_field(
                    &FieldId::ElseExpires,
                    "Wait for them for",
                    "If they do not answer either, the workflow stops.",
                    window,
                    cx,
                ));
        }
        block
            .children(self.field_notes(&FieldId::Expiry, cx))
            .into_any_element()
    }

    // -----------------------------------------------------------------------
    // Choose a path
    // -----------------------------------------------------------------------

    fn if_fields(&mut self, step: &IfStep, window: &mut Window, cx: &mut Context<Self>) -> Fields {
        let t = design::tokens(cx);
        let mut main = self.top_notes(&FieldNames::new(), cx);
        let left = self.looked_at_shape(step);
        let looks_at = self.names().chip(&step.left);
        main.push(
            Self::section("workflow-step-look-part", "Look at", cx)
                .child(
                    Self::frame(false, false, cx)
                        .id("workflow-step-look-at")
                        .test_support()
                        .role(Role::Note)
                        .aria_label(shown(sovra_core::workflows::line_words(
                            std::slice::from_ref(&looks_at),
                        )))
                        .px(t.space.small)
                        .children(look::line(&[looks_at], cx)),
                )
                .children(self.earlier_link(&Picker::LookAt, window, cx))
                .children(self.field_notes(&FieldId::LookAt, cx))
                .into_any_element(),
        );
        let compare = self.comparison(step, left.as_ref(), window, cx);
        main.push(compare);
        main.push(Self::help(
            "workflow-step-paths-help".to_owned(),
            "When that is so, the Yes path runs. When it is not, the No path does.",
            cx,
        ));
        Fields {
            main,
            more: Vec::new(),
        }
    }

    /// The comparisons that make sense for what is looked at, and what it is
    /// compared with.
    fn comparison(
        &mut self,
        step: &IfStep,
        left: Option<&Shape>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut offered: Vec<(Option2, u8)> = Vec::new();
        let (is, contains, more, empty, one_of) = match left {
            Some(Shape::Text) | None => (true, true, left.is_none(), true, true),
            Some(Shape::Number) => (true, false, true, false, true),
            Some(Shape::YesNo) => (true, false, false, false, false),
            Some(Shape::List(_)) => (false, true, false, true, false),
            Some(Shape::Record(_)) => (false, false, false, true, false),
        };
        for (shown, option, code) in [
            (is, ("is", "is"), 0),
            (contains, ("contains", "contains"), 1),
            (more, ("more", "is more than"), 2),
            (empty, ("empty", "is empty"), 3),
            (one_of, ("one-of", "is one of"), 4),
        ] {
            if shown {
                offered.push(((option.0, option.1.to_owned()), code));
            }
        }
        let now = match step.test {
            Comparison::Equals { .. } => 0,
            Comparison::Contains { .. } => 1,
            Comparison::IsMoreThan { .. } => 2,
            Comparison::IsEmpty => 3,
            Comparison::IsOneOf { .. } => 4,
        };
        let codes: Vec<u8> = offered.iter().map(|(_, code)| *code).collect();
        let mut compare =
            Self::group("workflow-step-compare-part", "What to check", cx).child(Self::choices(
                "workflow-step-compare",
                "Check that it",
                offered.into_iter().map(|(option, _)| option).collect(),
                codes.iter().position(|code| *code == now),
                &pick(move |this, at, _, cx| {
                    let code = codes.get(at).copied().unwrap_or(3);
                    let build = |this: &Self| {
                        this.with_if(|step| {
                            let kept = match &step.test {
                                Comparison::Equals { value }
                                | Comparison::Contains { value }
                                | Comparison::IsMoreThan { value } => value.clone(),
                                Comparison::IsEmpty | Comparison::IsOneOf { .. } => Input::Blank {
                                    ask: COMPARE_WITH.to_owned(),
                                },
                            };
                            step.test = match (code, &step.test) {
                                (0, Comparison::Equals { .. })
                                | (1, Comparison::Contains { .. })
                                | (2, Comparison::IsMoreThan { .. })
                                | (4, Comparison::IsOneOf { .. }) => return Ok(()),
                                (0, _) => Comparison::Equals { value: kept },
                                (1, _) => Comparison::Contains { value: kept },
                                (2, _) => Comparison::IsMoreThan { value: kept },
                                (4, _) => Comparison::IsOneOf {
                                    values: match kept {
                                        Input::Value(value) => vec![value],
                                        Input::From(_)
                                        | Input::Template(_)
                                        | Input::Blank { .. } => Vec::new(),
                                    },
                                },
                                _ => Comparison::IsEmpty,
                            };
                            Ok(())
                        })
                    };
                    this.send_reshaping(&FieldId::Compare, None, build, cx);
                }),
                cx,
            ));
        let wanted = compared_shape(&step.test, left);
        match &step.test {
            Comparison::IsEmpty => {}
            Comparison::Equals { value }
            | Comparison::Contains { value }
            | Comparison::IsMoreThan { value } => {
                compare = compare.children(self.compared_with(value, &wanted, window, cx));
            }
            Comparison::IsOneOf { values } => {
                compare = compare.children(self.one_of_rows(values, &wanted, window, cx));
            }
        }
        compare
            .children(self.field_notes(&FieldId::Compare, cx))
            .into_any_element()
    }

    /// What an **If** compares with, when that is one value.
    fn compared_with(
        &mut self,
        value: &Input,
        wanted: &Shape,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let t = design::tokens(cx);
        let blank = matches!(value, Input::Blank { .. });
        let mut parts = Vec::new();
        if let Some(pieces) = self.pieces(value) {
            // Only Sovra's helper makes one of these. A value that is typed or
            // chosen here takes its place.
            parts.push(
                h_flex()
                    .id("workflow-step-compare-other")
                    .test_support()
                    .role(Role::Note)
                    .aria_label(shown(format!(
                        "Now it is compared with {}",
                        sovra_core::workflows::line_words(&pieces)
                    )))
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .items_center()
                    .gap(t.space.compact)
                    .child(div().child(Self::label("Now", cx)))
                    .children(look::line(&pieces, cx))
                    .into_any_element(),
            );
        }
        if *wanted == Shape::YesNo {
            let on = match value {
                Input::Value(Value::YesNo(yes)) => Some(usize::from(!*yes)),
                Input::Value(_) | Input::From(_) | Input::Template(_) | Input::Blank { .. } => None,
            };
            parts.push(Self::choices(
                "workflow-step-compare-yes-no",
                "",
                vec![("yes", "Yes".to_owned()), ("no", "No".to_owned())],
                on,
                &pick(|this, at, _, cx| {
                    let built = this.with_if(|step| {
                        let value = Input::Value(Value::YesNo(at == 0));
                        if let Comparison::Equals { .. } = step.test {
                            step.test = Comparison::Equals { value };
                        }
                        Ok(())
                    });
                    this.send_or_say(&FieldId::Compare, built, cx);
                }),
                cx,
            ));
            return parts;
        }
        let accepted = match value {
            Input::Value(value) => value_text(value),
            Input::From(_) | Input::Template(_) | Input::Blank { .. } => String::new(),
        };
        let hint = match wanted {
            Shape::Number => "A number, such as 300",
            Shape::Text | Shape::YesNo | Shape::List(_) | Shape::Record(_) => "Write it here",
        };
        let field = FieldId::CompareValue;
        let input = self.field(&field, &accepted, hint, window, cx);
        let asks = blank && input.text(cx).trim().is_empty();
        if asks {
            parts.push(Self::label_of_a_need("This", true, cx));
        }
        parts.push(self.boxed((&field, "Compare with"), &input, asks, None, window, cx));
        parts.extend(self.field_notes(&field, cx));
        parts
    }

    /// The values of **is one of**, each in a box of its own.
    fn one_of_rows(
        &mut self,
        values: &[Value],
        wanted: &Shape,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        let own = own_ids("value", values.iter().map(value_text));
        for (at, value) in values.iter().enumerate() {
            let field = FieldId::OneOf(at);
            let remove = design::quiet_icon_button(
                ("workflow-step-one-of-remove", at),
                IconName::X,
                format!("Take out value {}", at + 1),
                cx,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                let gone = FieldId::OneOf(at);
                if !this.save_rows(Some(&gone), cx) {
                    // Taking this one out would move the words that cannot be
                    // used.
                    this.send_or_say(&FieldId::Compare, Err(VALUE_FIRST.to_owned()), cx);
                    return;
                }
                let build = |this: &Self| {
                    this.with_if(|step| {
                        if let Comparison::IsOneOf { values } = &mut step.test
                            && at < values.len()
                        {
                            values.remove(at);
                        }
                        Ok(())
                    })
                };
                this.send_reshaping(&FieldId::Compare, Some(&gone), build, cx);
            }))
            .map(design::in_sight);
            let input = self.field(&field, &value_text(value), "", window, cx);
            let after = div()
                .id(own[at].clone())
                .flex_shrink_0()
                .child(remove)
                .into_any_element();
            let name = format!("Value {}", at + 1);
            rows.push(self.boxed((&field, &name), &input, false, Some(after), window, cx));
            rows.extend(self.field_notes(&field, cx));
        }
        let adds = wanted.clone();
        rows.push(
            Self::quiet(
                "workflow-step-one-of-add",
                IconName::Plus,
                "Add a value",
                cx,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.save_rows(None, cx);
                let built = this.with_if(|step| {
                    if let Comparison::IsOneOf { values } = &mut step.test {
                        values.push(match adds {
                            Shape::Number => Value::number(0),
                            Shape::YesNo => Value::YesNo(true),
                            Shape::Text | Shape::List(_) | Shape::Record(_) => {
                                Value::text(format!("Value {}", values.len() + 1))
                            }
                        });
                    }
                    Ok(())
                });
                this.send_or_say(&FieldId::Compare, built, cx);
            }))
            .map(design::in_sight)
            .into_any_element(),
        );
        rows
    }

    // -----------------------------------------------------------------------
    // Wait and Stop here
    // -----------------------------------------------------------------------

    fn wait_fields(
        &mut self,
        step: &WaitStep,
        more: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Fields {
        let mut fields = Fields {
            main: self.top_notes(&FieldNames::new(), cx),
            more: Vec::new(),
        };
        let until = matches!(step.wait, WaitFor::Until { .. });
        let mut wait =
            Self::group("workflow-step-wait-part", "How long to wait", cx).child(Self::choices(
                "workflow-step-wait-kind",
                "Wait",
                vec![
                    ("for", "For a while".to_owned()),
                    ("until", "Until a date and time".to_owned()),
                ],
                Some(usize::from(until)),
                &pick(|this, at, _, cx| {
                    // A day from now, on the minute, is where "until" starts.
                    let tomorrow = Timestamp((this.now.0 / 60_000) * 60_000 + 86_400_000);
                    let longest = this.ahead.limits.run_time_ms;
                    let built = this.with_wait(|wait| {
                        wait.wait = match (at, wait.wait) {
                            (0, WaitFor::Until { .. }) => WaitFor::Duration { ms: NEW_WAIT_MS },
                            (1, WaitFor::Duration { .. }) => WaitFor::Until {
                                at: tomorrow,
                                // As long as a run may take: the length they
                                // had would end before the day.
                                at_most_ms: longest,
                            },
                            (_, same) => same,
                        };
                        Ok(())
                    });
                    this.send_or_say(&FieldId::WaitKind, built, cx);
                }),
                cx,
            ));
        match step.wait {
            WaitFor::Duration { .. } => {
                wait = wait.child(self.span_field(&FieldId::WaitFor, "How long", "", window, cx));
            }
            WaitFor::Until { at, .. } => {
                if let Some(at) = ClockTime::from_local_time(self.zone.local(at)) {
                    let when = self.moment_field(&FieldId::WaitUntil, "Until", at, window, cx);
                    wait = wait.child(when);
                }
                let shown = self.step_id().and_then(|id| self.definition.find(id));
                if more && limit_of_its_own(&self.definition, shown).is_some() {
                    let limit = self.span_field(
                        &FieldId::WaitLimit,
                        "And never longer than",
                        "If this much time passes first, the workflow stops and says so.",
                        window,
                        cx,
                    );
                    fields.more.push(limit);
                }
            }
        }
        fields.main.push(
            wait.children(self.field_notes(&FieldId::WaitKind, cx))
                .into_any_element(),
        );
        fields
    }

    fn stop_fields(
        &mut self,
        step: &StopStep,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Fields {
        let mut main = self.top_notes(&FieldNames::new(), cx);
        main.push(self.rich_text(
            &Owner::Message,
            "What it says when it stops",
            &step.message,
            "Why it stops here",
            true,
            window,
            cx,
        ));
        Fields {
            main,
            more: Vec::new(),
        }
    }

    // -----------------------------------------------------------------------
    // What every step has behind More
    // -----------------------------------------------------------------------

    /// A step's own name and note.
    pub(super) fn name_and_note(
        &mut self,
        step: &Step,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let words = |of: &std::collections::BTreeMap<_, String>| {
            of.get(step.id()).cloned().unwrap_or_default()
        };
        let label = words(&self.definition.editor.labels);
        let note = words(&self.definition.editor.notes);
        vec![
            self.text_field(
                &FieldId::Label,
                "Your own name for it",
                "",
                &label,
                "Shown on the card instead of what it does",
                window,
                cx,
            ),
            self.text_field(
                &FieldId::Note,
                "A note to yourself",
                "",
                &note,
                "It changes nothing the step does",
                window,
                cx,
            ),
        ]
    }

    /// Whether something is said about a field behind **More**, so that it has
    /// to be in sight.
    pub(super) fn more_has_words(&self) -> bool {
        let part = self.subject_key();
        self.problems
            .keys()
            .chain(self.refused_at().iter())
            .any(|(of, field)| *of == part && Kept::of(field) == Kept::InMore)
    }
}
