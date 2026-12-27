//! What the step editor shows for each kind of step: a **Do** and its inputs,
//! an **Ask me first**, an **If**, a **Wait** and a **Stop**.

use gpui_kit::assets::IconName;
use gpui_kit::component::{button::ButtonVariants as _, h_flex, switch::Switch, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    SharedString, Styled as _, Window, div,
};
use sovra_core::Timestamp;
use sovra_core::workflows::{
    ActionSpec, AskKind, AskStep, BuiltinAction, CallTest, ClockTime, Comparison, DoStep,
    EffectClass, FieldKind, FormField, IfStep, Input, InputSpec, OnExpiry, Shape, Step, StopStep,
    Value, WaitFor, WaitStep, Wanted, Who, connected_tool, result_words,
};

use super::super::new_step::NEW_WAIT_MS;
use super::super::parts::shown;
use super::super::step_words::{
    SpanUnit, action_words, blank_question, guards_final, input_order, label_of, wrapping_button,
};
use super::boxes::{is_a_folder, limit_of_its_own, ways_to_give};
use super::edits::{compared_shape, text_given, value_text};
use super::parts::{Option2, Owner, own_ids, pick};
use super::{FieldId, FieldNames, How, Picker, StepEditor, StepEditorEvent};
use crate::design;

const ONLY_WRITTEN_HERE: &str =
    "A folder has to be chosen here, so you can see exactly where this workflow reaches.";
/// What a whole folder location looks like on this kind of computer.
const TYPED_FOLDER_HELP: &str = if cfg!(target_os = "windows") {
    "Type the whole location of the folder, such as C:\\Users\\Sam\\Documents\\Invoices, then \
     press Enter."
} else if cfg!(target_os = "macos") {
    "Type the whole location of the folder, such as /Users/sam/Documents/Invoices, then press \
     Enter."
} else {
    "Type the whole location of the folder, such as /home/sam/Documents/Invoices, then press \
     Enter."
};
const VALUE_FIRST: &str =
    "One of the other values cannot be used yet. Put it right, or take it out first.";
const FOLDER_WINDOW_OPEN: &str =
    "The folder window is open. Choose the folder there, or close it first.";
const NOT_CHECKED_YET: &str = "Sovra goes by the name written here. It does not yet check that \
     the person answering is really them.";

impl StepEditor {
    pub(super) fn step_parts(
        &mut self,
        step: &Step,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        match step {
            Step::Do(step) => self.do_parts(step, window, cx),
            Step::AskMeFirst(step) => self.ask_parts(step, window, cx),
            Step::If(step) => self.if_parts(step, window, cx),
            Step::Wait(step) => self.wait_parts(step, window, cx),
            Step::Stop(step) => self.stop_parts(step, window, cx),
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
            .gap(t.space.hair)
            .child(Self::label(label, cx))
            .when(!help.is_empty(), |block| {
                block.child(Self::help(format!("{}-help", field.dom()), help, cx))
            })
            .child(
                h_flex()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .items_start()
                    .gap(t.space.small)
                    .child(
                        div()
                            .w(t.workflow.number_width)
                            .max_w_full()
                            .flex_shrink_0()
                            .child(number),
                    )
                    .child(div().flex_1().min_w_0().child(units)),
            )
            .child(design::label_in_sight())
            .children(self.field_notes(field, cx))
            .into_any_element()
    }

    // -----------------------------------------------------------------------
    // Do
    // -----------------------------------------------------------------------

    fn do_parts(
        &mut self,
        step: &DoStep,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let t = design::tokens(cx);
        let catalogue = self.apps.actions().clone();
        let spec = catalogue.get(&step.action);
        // Something the action does not take has no field to say it beside.
        let names: FieldNames = spec
            .map(|spec| spec.inputs.keys().cloned().collect())
            .unwrap_or_default();
        let mut parts = self.top_notes(&names, cx);

        // What is still blank, in one line.
        let waiting: Vec<String> = spec
            .map(|spec| {
                input_order(spec)
                    .into_iter()
                    .filter(|name| match step.inputs.get(*name) {
                        Some(Input::Blank { .. }) => true,
                        Some(Input::Value(_) | Input::From(_) | Input::Template(_)) => false,
                        None => spec.inputs.get(*name).is_some_and(|input| input.required),
                    })
                    .map(|name| {
                        label_of(
                            name,
                            spec.inputs
                                .get(name)
                                .map_or("", |input| input.label.as_str()),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        if !waiting.is_empty() {
            parts.push(Self::line(
                "workflow-step-blanks".to_owned(),
                IconName::PenLine,
                None,
                format!("Still to fill in: {}.", waiting.join(", ")),
                Role::Note,
                cx,
            ));
        }

        let in_an_app = connected_tool(&step.action).is_some();
        let choosing = self.choosing_action;
        let list = choosing.then(|| self.action_list(false, window, cx));
        let mut does = Self::section("workflow-step-does", "What this step does", cx);
        if in_an_app {
            does = does
                .children(self.where_and_what(&step.action, cx))
                .children(self.in_its_way(&step.action, cx));
        } else {
            let (title, about) = action_words(&self.apps, &step.action).map_or_else(
                || {
                    (
                        format!("\"{}\"", step.action),
                        "This Sovra does not have this action. Choose another.".to_owned(),
                    )
                },
                |words| (words.title, words.about),
            );
            does = does
                .child(Self::label(&title, cx))
                .child(Self::help("workflow-step-does-help".to_owned(), &about, cx))
                .child(
                    h_flex().w_full().min_w_0().flex_wrap().child(
                        design::button(
                            "workflow-step-change-action",
                            if choosing {
                                "Keep what it does"
                            } else {
                                "Change what it does"
                            },
                            cx,
                        )
                        .ghost()
                        .on_click(cx.listener(|this, _, _, cx| {
                            if this.choosing_action {
                                this.close_the_list();
                            } else {
                                this.choose_what_it_does(false);
                            }
                            cx.notify();
                        }))
                        .map(design::in_sight),
                    ),
                );
        }
        parts.push(
            does.when(choosing, |section| {
                section.child(Self::help(
                    "workflow-step-change-help".to_owned(),
                    "What the step is given now is kept where it still fits. Every other part \
                     becomes a blank for you to fill in.",
                    cx,
                ))
            })
            .children(list)
            .children(self.field_notes(&FieldId::Action, cx))
            .into_any_element(),
        );

        if let Some(spec) = spec {
            parts.extend(Self::choose_a_file(step, spec, cx));
            // What an app takes besides what it needs can be a long list, so it is
            // folded away until it is asked for. What the step is given, or what
            // something is said about, is never hidden.
            let order = input_order(spec);
            let is_extra = |name: &String| {
                in_an_app && spec.inputs.get(name).is_some_and(|input| !input.required)
            };
            let in_use = |name: &String| {
                step.inputs.contains_key(name)
                    || self.has_words_about(name)
                    || !self.findings_beside(name, &names).is_empty()
            };
            let (extra, first): (Vec<&String>, Vec<&String>) = order
                .into_iter()
                .partition(|name| is_extra(name) && (self.in_other.more_inputs || !in_use(name)));
            for name in first {
                parts.extend(self.input_of(step, spec, name, &names, window, cx));
            }
            if !extra.is_empty() {
                let labels: Vec<&str> = extra
                    .iter()
                    .filter_map(|name| Some(spec.inputs.get(*name)?.label.as_str()))
                    .collect();
                parts.push(self.more_choices(&labels, cx));
                if self.in_other.more_inputs {
                    for name in extra {
                        parts.extend(self.input_of(step, spec, name, &names, window, cx));
                    }
                }
            }
        }
        // Something the step is given that its action does not take.
        for name in step.inputs.keys() {
            if spec.is_some_and(|spec| spec.inputs.contains_key(name)) {
                continue;
            }
            let field = FieldId::How(name.clone());
            let of = name.clone();
            parts.push(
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
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .flex_wrap()
                        .gap(t.space.compact)
                        .child(
                            design::button(
                                SharedString::from(format!("workflow-step-clear-{name}")),
                                "Take it away",
                                cx,
                            )
                            .ghost()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let built = this.clear_input(&of);
                                this.send_or_say(&FieldId::How(of.clone()), built, cx);
                            }))
                            .map(design::in_sight),
                        ),
                )
                .children(self.field_notes(&field, cx))
                .into_any_element(),
            );
        }
        parts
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
        let stricter = spec.stricter.iter().any(|case| {
            case.class == EffectClass::Final
                && matches!(
                    &case.when,
                    CallTest::InputIs { input, value }
                        if input == name && *value == Value::YesNo(true)
                )
        });
        Some(self.input_part(step, name, wanted, stricter, names, window, cx))
    }

    /// The button that shows, or puts away, everything a step in an app can be given
    /// besides what it needs.
    fn more_choices(&self, labels: &[&str], cx: &mut Context<Self>) -> AnyElement {
        /// How many are named beside the button before it says "and more".
        const NAMED: usize = 4;
        let t = design::tokens(cx);
        let open = self.in_other.more_inputs;
        let mut named = labels
            .iter()
            .take(NAMED)
            .copied()
            .collect::<Vec<_>>()
            .join(", ");
        if labels.len() > NAMED {
            named.push_str(" and more");
        }
        v_flex()
            .w_full()
            .min_w_0()
            .items_start()
            .gap(t.space.hair)
            .child(
                wrapping_button(
                    "workflow-step-more-inputs",
                    if open {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    },
                    format!("More choices ({})", labels.len()),
                    cx,
                )
                .toggled(open)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.in_other.more_inputs = !this.in_other.more_inputs;
                    cx.notify();
                }))
                .map(design::in_sight),
            )
            .when(!open, |block| {
                block.child(Self::help(
                    "workflow-step-more-inputs-help".to_owned(),
                    &format!("The step works without these: {named}."),
                    cx,
                ))
            })
            .into_any_element()
    }

    /// The button that gives a step its file and the folder it is in at once,
    /// for an action that takes both.
    fn choose_a_file(step: &DoStep, spec: &ActionSpec, cx: &Context<Self>) -> Option<AnyElement> {
        let (file, folder) =
            BuiltinAction::named(&spec.name).and_then(BuiltinAction::file_and_folder)?;
        let asks = StepEditorEvent::PickFile {
            step: step.id.clone(),
            folder: folder.to_owned(),
            file: file.to_owned(),
        };
        Some(
            Self::section("workflow-step-part-choose-file", "Which file", cx)
                .child(Self::help(
                    "workflow-step-choose-file-help".to_owned(),
                    "Choosing it here fills in the folder and the name below.",
                    cx,
                ))
                .child(
                    h_flex().w_full().min_w_0().flex_wrap().child(
                        design::button("workflow-step-choose-file", "Choose a file…", cx)
                            .icon(IconName::File)
                            .on_click(cx.listener(move |_, _, _, cx| cx.emit(asks.clone())))
                            .map(design::in_sight),
                    ),
                )
                .into_any_element(),
        )
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one input of one step: the step, the input and what its action says of it"
    )]
    fn input_part(
        &mut self,
        step: &DoStep,
        name: &str,
        wanted: &InputSpec,
        stricter: bool,
        names: &FieldNames,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let label = label_of(name, &wanted.label);
        let heading = if wanted.required {
            format!("{label} (needed)")
        } else {
            format!("{label} (optional)")
        };
        let given = step.inputs.get(name);
        let field = FieldId::How(name.to_owned());
        let question = blank_question(name, self.spec_of(step));
        let is_folder = is_a_folder(wanted);
        let ways = ways_to_give(wanted);
        let how = self.way_given(&self.subject_key(), name, wanted, given);

        let mut block = Self::section(&format!("workflow-step-part-{name}"), &heading, cx).when(
            !wanted.help.is_empty(),
            |section| {
                section.child(Self::help(
                    format!("workflow-step-part-{name}-help"),
                    &wanted.help,
                    cx,
                ))
            },
        );

        if is_folder {
            let (icon, said) = match given {
                Some(Input::Value(Value::Text(location))) => {
                    (IconName::FolderOpen, format!("Chosen: {location}"))
                }
                Some(Input::From(_) | Input::Template(_)) => (
                    IconName::CircleX,
                    "Taken from an earlier step, which a folder cannot be. Choose it here."
                        .to_owned(),
                ),
                Some(Input::Blank { .. } | Input::Value(_)) | None => {
                    (IconName::Folder, "Not chosen yet.".to_owned())
                }
            };
            let (of_step, of_input) = (step.id.clone(), name.to_owned());
            let later = name.to_owned();
            let ask = question.clone();
            let is_blank = matches!(given, Some(Input::Blank { .. }));
            block = block
                .child(Self::line(
                    format!("workflow-step-folder-{name}"),
                    icon,
                    None,
                    said,
                    Role::Note,
                    cx,
                ))
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .flex_wrap()
                        .gap(t.space.compact)
                        .child(
                            design::button(
                                SharedString::from(format!("workflow-step-choose-{name}")),
                                "Choose a folder…",
                                cx,
                            )
                            .icon(IconName::FolderOpen)
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(StepEditorEvent::PickFolder {
                                    step: of_step.clone(),
                                    input: of_input.clone(),
                                });
                            }))
                            .map(design::in_sight),
                        )
                        .when(!is_blank, |row| {
                            row.child(
                                design::button(
                                    SharedString::from(format!("workflow-step-later-{name}")),
                                    "Leave it for later",
                                    cx,
                                )
                                .ghost()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let built =
                                        this.set_input(&later, Input::Blank { ask: ask.clone() });
                                    this.send_or_say(&FieldId::How(later.clone()), built, cx);
                                }))
                                .map(design::in_sight),
                            )
                        }),
                )
                .child(Self::help(
                    format!("workflow-step-part-{name}-why"),
                    ONLY_WRITTEN_HERE,
                    cx,
                ));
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
                    "Looking at that folder…".to_owned(),
                    Role::Status,
                    cx,
                ));
            }
            if self.types_folder(name) {
                // Only once the folder window could not open: the location
                // is typed in full, and checked the way a chosen one is.
                let accepted = match given {
                    Some(Input::Value(Value::Text(location))) => location.clone(),
                    Some(
                        Input::Value(_) | Input::From(_) | Input::Template(_) | Input::Blank { .. },
                    )
                    | None => String::new(),
                };
                block = block.child(self.text_field(
                    &FieldId::Folder(name.to_owned()),
                    "Where the folder is",
                    TYPED_FOLDER_HELP,
                    &accepted,
                    "",
                    window,
                    cx,
                ));
            }
        } else {
            let options: Vec<Option2> = ways
                .iter()
                .map(|way| match way {
                    How::Type => ("type", "Type it".to_owned()),
                    How::Earlier => ("earlier", "Use something from an earlier step".to_owned()),
                    How::Text => ("text", "Write text with earlier results in it".to_owned()),
                    How::Later => ("later", "Leave it for later".to_owned()),
                })
                .collect();
            let (of, ask, offered) = (name.to_owned(), question.clone(), ways.clone());
            block = block.child(Self::choices(
                &format!("workflow-step-how-{name}"),
                "How to give it",
                options,
                ways.iter().position(|way| *way == how),
                &pick(move |this, at, _, cx| {
                    let Some(way) = offered.get(at).copied() else {
                        return;
                    };
                    let field = FieldId::How(of.clone());
                    let key = this.key(&field);
                    this.picker = None;
                    if way != How::Later {
                        this.left.remove(&key);
                    }
                    match way {
                        How::Later => {
                            this.how.remove(&key);
                            this.left.insert(key);
                            let already = this.the_do().is_ok_and(|step| {
                                matches!(step.inputs.get(&of), Some(Input::Blank { .. }))
                            });
                            if !already {
                                let built = this.set_input(&of, Input::Blank { ask: ask.clone() });
                                this.send_or_say(&field, built, cx);
                            }
                        }
                        How::Earlier => {
                            this.how.insert(key, way);
                            this.picker = Some(Picker::Fill(of.clone()));
                        }
                        How::Type | How::Text => {
                            this.how.insert(key, way);
                        }
                    }
                    this.let_go_with_boxes(&this.subject_key());
                    cx.notify();
                }),
                cx,
            ));
            if wanted.place.is_some() {
                block = block.child(Self::help(
                    format!("workflow-step-part-{name}-why"),
                    "This has to be written here, so you can see exactly where this workflow \
                     reaches.",
                    cx,
                ));
            }
        }

        // A blank can carry a question of its own, by Sovra's helper or by the
        // person. It is said where the answer goes.
        if let Some(Input::Blank { ask }) = given
            && how != How::Later
            && !is_folder
            && !ask.trim().is_empty()
            && *ask != question
        {
            block = block.child(Self::help(
                format!("workflow-step-part-{name}-asks"),
                ask,
                cx,
            ));
        }

        // What is filled in for the way that is chosen.
        match how {
            How::Later => {
                let ask = match given {
                    Some(Input::Blank { ask }) => Some(ask.clone()),
                    Some(Input::Value(_) | Input::From(_) | Input::Template(_)) | None => None,
                };
                if let Some(ask) = ask {
                    block = block.child(self.text_field(
                        &FieldId::Ask(name.to_owned()),
                        "The question to ask when it is filled in",
                        "",
                        &ask,
                        &question,
                        window,
                        cx,
                    ));
                }
            }
            How::Type => match wanted.shape {
                Shape::Text if !wanted.choices.is_empty() => {
                    let chosen = match given {
                        Some(Input::Value(Value::Text(text))) => {
                            wanted.choices.iter().position(|choice| choice == text)
                        }
                        Some(_) | None => None,
                    };
                    let (of, choices) = (name.to_owned(), wanted.choices.clone());
                    block = block.child(Self::choices(
                        &format!("workflow-step-choice-of-{name}"),
                        &label,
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
                            let built =
                                this.set_input(&of, Input::Value(Value::text(choice.as_str())));
                            this.send_or_say(&FieldId::How(of.clone()), built, cx);
                        }),
                        cx,
                    ));
                }
                Shape::YesNo => {
                    let of = name.to_owned();
                    // An app decides for itself what an answer nobody gave means.
                    let blank = matches!(given, Some(Input::Blank { .. }))
                        || (given.is_none() && connected_tool(&step.action).is_some());
                    block = if blank {
                        // A switch would show a no that nobody gave.
                        block.child(Self::choices(
                            &format!("workflow-step-yes-no-{name}"),
                            "Yes or no",
                            vec![("yes", "Yes".to_owned()), ("no", "No".to_owned())],
                            None,
                            &pick(move |this, at, _, cx| {
                                let built =
                                    this.set_input(&of, Input::Value(Value::YesNo(at == 0)));
                                this.send_or_say(&FieldId::How(of.clone()), built, cx);
                            }),
                            cx,
                        ))
                    } else {
                        let on = matches!(given, Some(Input::Value(Value::YesNo(true))));
                        block.child(
                            div()
                                .id(SharedString::from(format!(
                                    "workflow-step-switch-{name}-row"
                                )))
                                .child(
                                    Switch::new(SharedString::from(format!(
                                        "workflow-step-switch-{name}"
                                    )))
                                    .checked(on)
                                    .label(if on { "Yes" } else { "No" })
                                    .accessibility_label(SharedString::from(label.clone()))
                                    .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                                        let built = this
                                            .set_input(&of, Input::Value(Value::YesNo(*checked)));
                                        this.send_or_say(&FieldId::How(of.clone()), built, cx);
                                    })),
                                )
                                .map(design::group_in_sight),
                        )
                    };
                    if stricter {
                        let choosing = if blank { "A yes" } else { "Turning this on" };
                        block = block.child(Self::line(
                            format!("workflow-step-part-{name}-stricter"),
                            IconName::TriangleAlert,
                            None,
                            format!(
                                "{choosing} means the step cannot be undone, so it will need a \
                                 yes-or-no question before it."
                            ),
                            Role::Note,
                            cx,
                        ));
                    }
                }
                Shape::Text | Shape::Number | Shape::List(_) | Shape::Record(_) => {
                    let accepted = match given {
                        Some(Input::Value(value)) => value_text(value),
                        Some(Input::From(_) | Input::Template(_) | Input::Blank { .. }) | None => {
                            String::new()
                        }
                    };
                    let typed = FieldId::Typed(name.to_owned());
                    let input = self.text_box(&typed, &label, &accepted, "", window, cx);
                    if matches!(wanted.shape, Shape::List(_)) {
                        block = block.child(Self::help(
                            format!("workflow-step-part-{name}-lines"),
                            "Write one on each line.",
                            cx,
                        ));
                    }
                    block = block.child(input).children(self.field_notes(&typed, cx));
                }
            },
            How::Earlier => {
                let said = match given {
                    Some(Input::From(reference)) => {
                        format!("Uses {}.", result_words(&self.definition, reference))
                    }
                    Some(Input::Value(_) | Input::Template(_) | Input::Blank { .. }) | None => {
                        "Nothing chosen yet.".to_owned()
                    }
                };
                let open = self.picker == Some(Picker::Fill(name.to_owned()));
                let toggle = name.to_owned();
                block = block
                    .child(Self::line(
                        format!("workflow-step-from-{name}"),
                        IconName::Link,
                        None,
                        said,
                        Role::Note,
                        cx,
                    ))
                    .child(
                        h_flex().w_full().min_w_0().flex_wrap().child(
                            design::button(
                                SharedString::from(format!("workflow-step-pick-{name}")),
                                if open {
                                    "Close the list"
                                } else {
                                    "Choose from earlier steps"
                                },
                                cx,
                            )
                            .ghost()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let picker = Picker::Fill(toggle.clone());
                                this.picker =
                                    (this.picker.as_ref() != Some(&picker)).then_some(picker);
                                cx.notify();
                            }))
                            .map(design::in_sight),
                        ),
                    );
                if open {
                    block = block.child(self.source_list(
                        Wanted::Fill(&wanted.shape),
                        Some(name),
                        window,
                        cx,
                    ));
                }
            }
            How::Text => {
                let owner = Owner::Input(name.to_owned());
                let template = text_given(given);
                block = block.child(self.text_with_results(&owner, &label, &template, window, cx));
            }
        }

        if !wanted.required && given.is_some() {
            let of = name.to_owned();
            block = block.child(
                h_flex().w_full().min_w_0().flex_wrap().child(
                    design::button(
                        SharedString::from(format!("workflow-step-clear-{name}")),
                        "Clear it",
                        cx,
                    )
                    .ghost()
                    .icon(IconName::X)
                    .accessibility_label(SharedString::from(format!("Clear {label}")))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let built = this.clear_input(&of);
                        this.send_or_say(&FieldId::How(of.clone()), built, cx);
                    }))
                    .map(design::in_sight),
                ),
            );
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
        block
            .children(beside)
            .children(self.field_notes(&field, cx))
            .child(design::label_in_sight())
            .into_any_element()
    }

    // -----------------------------------------------------------------------
    // Ask me first
    // -----------------------------------------------------------------------

    fn ask_parts(
        &mut self,
        step: &AskStep,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let t = design::tokens(cx);
        let mut parts = self.top_notes(&FieldNames::new(), cx);
        let guards = guards_final(&self.definition, self.apps.actions(), &step.id);

        let question =
            self.text_with_results(&Owner::Question, "Question", &step.question, window, cx);
        parts.push(
            Self::section("workflow-step-question-part", "The question", cx)
                .child(Self::help(
                    "workflow-step-question-help".to_owned(),
                    "What Sovra asks, in your own words.",
                    cx,
                ))
                .child(question)
                .into_any_element(),
        );

        // The answer.
        let mut answer = Self::section("workflow-step-answer-part", "The answer", cx);
        if guards {
            answer = answer.child(Self::line(
                "workflow-step-answer-locked".to_owned(),
                IconName::TriangleAlert,
                None,
                "The answer is yes or no. The next step cannot be undone, so it needs a question \
                 that can only be answered yes or no."
                    .to_owned(),
                Role::Note,
                cx,
            ));
        } else {
            let chosen = match step.answer {
                AskKind::Approval => 0,
                AskKind::Choice { .. } => 1,
                AskKind::Form { .. } => 2,
            };
            answer = answer.child(Self::choices(
                "workflow-step-answer",
                "What kind of answer",
                vec![
                    ("yes-no", "Yes or no".to_owned()),
                    ("one-of", "One of these".to_owned()),
                    ("details", "A few details".to_owned()),
                ],
                Some(chosen),
                &pick(move |this, at, _, cx| {
                    let build = |this: &Self| {
                        this.with_ask(|ask| {
                            ask.answer = match (at, &ask.answer) {
                                (0, _) => AskKind::Approval,
                                (1, AskKind::Choice { .. }) | (2, AskKind::Form { .. }) => {
                                    return Ok(());
                                }
                                (1, _) => AskKind::Choice {
                                    options: vec![
                                        "First choice".to_owned(),
                                        "Second choice".to_owned(),
                                    ],
                                },
                                _ => AskKind::Form {
                                    fields: vec![FormField::one_more(&[])],
                                },
                            };
                            Ok(())
                        })
                    };
                    this.send_reshaping(&FieldId::AnswerKind, None, build, cx);
                }),
                cx,
            ));
        }
        match &step.answer {
            AskKind::Approval => {}
            AskKind::Choice { options } => {
                let rows = own_ids("choice", options);
                for (at, option) in options.iter().enumerate() {
                    let field = FieldId::Choice(at);
                    let name = format!("Choice {}", at + 1);
                    let input = self.text_box(&field, &name, option, "", window, cx);
                    answer = answer
                        .child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .items_center()
                                .gap(t.space.compact)
                                .child(div().flex_1().min_w_0().child(input))
                                .child(
                                    div().id(rows[at].clone()).flex_shrink_0().child(
                                        design::round_icon_button(
                                            ("workflow-step-choice-remove", at),
                                            t.workflow.plus,
                                        )
                                        .icon(IconName::X)
                                        .ghost()
                                        .accessibility_label(SharedString::from(format!(
                                            "Remove choice {}",
                                            at + 1
                                        )))
                                        .tooltip("Remove this choice")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let build = |this: &Self| {
                                                this.with_ask(|ask| {
                                                    if let AskKind::Choice { options } =
                                                        &mut ask.answer
                                                        && at < options.len()
                                                    {
                                                        options.remove(at);
                                                    }
                                                    Ok(())
                                                })
                                            };
                                            this.send_reshaping(
                                                &FieldId::AnswerKind,
                                                Some(&FieldId::Choice(at)),
                                                build,
                                                cx,
                                            );
                                        }))
                                        .map(design::in_sight),
                                    ),
                                ),
                        )
                        .children(self.field_notes(&field, cx));
                }
                answer = answer.child(
                    h_flex().w_full().min_w_0().flex_wrap().child(
                        design::button("workflow-step-choice-add", "Add a choice", cx)
                            .ghost()
                            .icon(IconName::Plus)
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
                            .map(design::in_sight),
                    ),
                );
            }
            AskKind::Form { fields } => {
                let rows = own_ids("detail", fields.iter().map(|field| &field.name));
                for (at, detail) in fields.iter().enumerate() {
                    let asked = self.text_field(
                        &FieldId::FormLabel(at),
                        &format!("Detail {}: what to ask for", at + 1),
                        "",
                        &detail.label,
                        "",
                        window,
                        cx,
                    );
                    let kinds = [FieldKind::Text, FieldKind::Number, FieldKind::YesNo];
                    let kind = Self::choices(
                        &format!("workflow-step-detail-kind-{at}"),
                        &format!("Detail {}: the kind of answer", at + 1),
                        vec![
                            ("text", "Words".to_owned()),
                            ("number", "A number".to_owned()),
                            ("yes-no", "Yes or no".to_owned()),
                        ],
                        kinds.iter().position(|kind| *kind == detail.kind),
                        &pick(move |this, picked, _, cx| {
                            let built = this.with_ask(|ask| {
                                if let AskKind::Form { fields } = &mut ask.answer
                                    && let (Some(detail), Some(kind)) =
                                        (fields.get_mut(at), kinds.get(picked))
                                {
                                    detail.kind = *kind;
                                }
                                Ok(())
                            });
                            this.send_or_say(&FieldId::AnswerKind, built, cx);
                        }),
                        cx,
                    );
                    answer = answer.child(asked).child(kind).child(
                        h_flex().w_full().min_w_0().flex_wrap().child(
                            div().id(rows[at].clone()).flex_shrink_0().child(
                                design::button(
                                    ("workflow-step-detail-remove", at),
                                    format!("Remove detail {}", at + 1),
                                    cx,
                                )
                                .ghost()
                                .icon(IconName::X)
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
                                    this.send_reshaping(
                                        &FieldId::AnswerKind,
                                        Some(&gone),
                                        build,
                                        cx,
                                    );
                                }))
                                .map(design::in_sight),
                            ),
                        ),
                    );
                }
                answer = answer.child(
                    h_flex().w_full().min_w_0().flex_wrap().child(
                        design::button("workflow-step-detail-add", "Add a detail", cx)
                            .ghost()
                            .icon(IconName::Plus)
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
                    ),
                );
            }
        }
        parts.push(
            answer
                .children(self.field_notes(&FieldId::AnswerKind, cx))
                .into_any_element(),
        );

        // Who may answer.
        let named = match step.who.as_slice() {
            [Who::Me] | [] => None,
            [Who::Person { name }, ..] => Some(name.clone()),
            [Who::Me, ..] => Some(String::new()),
        };
        let mut who =
            Self::section("workflow-step-who-part", "Who may answer", cx).child(Self::choices(
                "workflow-step-who",
                "",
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
                    "Now it can be answered by: {}. Choosing above replaces them all.",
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
        parts.push(
            who.children(self.field_notes(&FieldId::Who, cx))
                .into_any_element(),
        );

        // How long it waits, and what then.
        let waits = self.span_field(&FieldId::Expires, "Wait for an answer for", "", window, cx);
        let mut ways: Vec<(Option2, u8)> = vec![(("stop", "Stop the workflow".to_owned()), 0)];
        if !guards {
            ways.push((("carry-on", "Carry on without an answer".to_owned()), 1));
        }
        ways.push((("someone-else", "Ask someone else".to_owned()), 2));
        let now = match step.on_expiry {
            OnExpiry::Refuse => 0,
            OnExpiry::Skip => 1,
            OnExpiry::AskSomeoneElse { .. } => 2,
        };
        let codes: Vec<u8> = ways.iter().map(|(_, code)| *code).collect();
        let mut waiting = Self::section("workflow-step-waits-part", "How long it waits", cx)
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
            waiting = waiting.child(Self::help(
                "workflow-step-expiry-locked".to_owned(),
                "The next step cannot be undone, so silence never lets it through: this \
                 question cannot carry on without an answer.",
                cx,
            ));
        }
        if let OnExpiry::AskSomeoneElse { who, .. } = &step.on_expiry {
            let name = match who.first() {
                Some(Who::Person { name }) => name.clone(),
                Some(Who::Me) | None => String::new(),
            };
            waiting = waiting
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
        parts.push(
            waiting
                .children(self.field_notes(&FieldId::Expiry, cx))
                .into_any_element(),
        );
        parts
    }

    // -----------------------------------------------------------------------
    // If
    // -----------------------------------------------------------------------

    fn if_parts(
        &mut self,
        step: &IfStep,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let t = design::tokens(cx);
        let mut parts = self.top_notes(&FieldNames::new(), cx);
        let left = self.looked_at_shape(step);

        let open = self.picker == Some(Picker::LookAt);
        let list = open.then(|| self.source_list(Wanted::LookAt, None, window, cx));
        parts.push(
            Self::section("workflow-step-look-part", "What to look at", cx)
                .child(Self::line(
                    "workflow-step-look-at".to_owned(),
                    IconName::Link,
                    None,
                    format!(
                        "It looks at {}.",
                        result_words(&self.definition, &step.left)
                    ),
                    Role::Note,
                    cx,
                ))
                .child(
                    h_flex().w_full().min_w_0().flex_wrap().child(
                        design::button(
                            "workflow-step-look-choose",
                            if open {
                                "Close the list"
                            } else {
                                "Choose from earlier steps"
                            },
                            cx,
                        )
                        .ghost()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.picker =
                                (this.picker != Some(Picker::LookAt)).then_some(Picker::LookAt);
                            cx.notify();
                        }))
                        .map(design::in_sight),
                    ),
                )
                .children(list)
                .children(self.field_notes(&FieldId::LookAt, cx))
                .into_any_element(),
        );

        // The comparisons that make sense for what is looked at.
        let mut offered: Vec<(Option2, u8)> = Vec::new();
        let (is, contains, more, empty, one_of) = match &left {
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
            Self::section("workflow-step-compare-part", "What to check", cx).child(Self::choices(
                "workflow-step-compare",
                "It",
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
                                    ask: "Compare it with what?".to_owned(),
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
        let wanted = compared_shape(&step.test, left.as_ref());
        let hint = match wanted {
            Shape::Number => "A number, such as 300.",
            Shape::Text | Shape::YesNo | Shape::List(_) | Shape::Record(_) => "",
        };
        match &step.test {
            Comparison::IsEmpty => {}
            Comparison::Equals { value }
            | Comparison::Contains { value }
            | Comparison::IsMoreThan { value } => {
                let other = match value {
                    Input::Value(_) => None,
                    Input::From(reference) => Some(format!(
                        "Now it is compared with {}. Type a value to replace that.",
                        result_words(&self.definition, reference)
                    )),
                    Input::Template(_) => Some(
                        "Now it is compared with text that holds earlier results. Type a value \
                         to replace that."
                            .to_owned(),
                    ),
                    Input::Blank { ask } => Some(format!("Still blank. {ask}")),
                };
                if let Some(other) = other {
                    compare = compare.child(Self::help(
                        "workflow-step-compare-other".to_owned(),
                        &other,
                        cx,
                    ));
                }
                if wanted == Shape::YesNo {
                    let on = match value {
                        Input::Value(Value::YesNo(yes)) => Some(usize::from(!*yes)),
                        Input::Value(_)
                        | Input::From(_)
                        | Input::Template(_)
                        | Input::Blank { .. } => None,
                    };
                    compare = compare.child(Self::choices(
                        "workflow-step-compare-yes-no",
                        "Compare with",
                        vec![("yes", "yes".to_owned()), ("no", "no".to_owned())],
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
                } else {
                    let accepted = match value {
                        Input::Value(value) => value_text(value),
                        Input::From(_) | Input::Template(_) | Input::Blank { .. } => String::new(),
                    };
                    compare = compare.child(self.text_field(
                        &FieldId::CompareValue,
                        "Compare with",
                        hint,
                        &accepted,
                        "",
                        window,
                        cx,
                    ));
                }
            }
            Comparison::IsOneOf { values } => {
                let rows = own_ids("value", values.iter().map(value_text));
                for (at, value) in values.iter().enumerate() {
                    let field = FieldId::OneOf(at);
                    let input = self.text_box(
                        &field,
                        &format!("Value {}", at + 1),
                        &value_text(value),
                        "",
                        window,
                        cx,
                    );
                    compare = compare
                        .child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .items_center()
                                .gap(t.space.compact)
                                .child(div().flex_1().min_w_0().child(input))
                                .child(
                                    div().id(rows[at].clone()).flex_shrink_0().child(
                                        design::round_icon_button(
                                            ("workflow-step-one-of-remove", at),
                                            t.workflow.plus,
                                        )
                                        .icon(IconName::X)
                                        .ghost()
                                        .accessibility_label(SharedString::from(format!(
                                            "Remove value {}",
                                            at + 1
                                        )))
                                        .tooltip("Remove this value")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let gone = FieldId::OneOf(at);
                                            if !this.save_rows(Some(&gone), cx) {
                                                // Taking this one out would move
                                                // the words that cannot be used.
                                                let why = Err(VALUE_FIRST.to_owned());
                                                this.send_or_say(&FieldId::Compare, why, cx);
                                                return;
                                            }
                                            let build = |this: &Self| {
                                                this.with_if(|step| {
                                                    if let Comparison::IsOneOf { values } =
                                                        &mut step.test
                                                        && at < values.len()
                                                    {
                                                        values.remove(at);
                                                    }
                                                    Ok(())
                                                })
                                            };
                                            this.send_reshaping(
                                                &FieldId::Compare,
                                                Some(&gone),
                                                build,
                                                cx,
                                            );
                                        }))
                                        .map(design::in_sight),
                                    ),
                                ),
                        )
                        .children(self.field_notes(&field, cx));
                }
                let adds = wanted;
                compare = compare.child(
                    h_flex().w_full().min_w_0().flex_wrap().child(
                        design::button("workflow-step-one-of-add", "Add a value", cx)
                            .ghost()
                            .icon(IconName::Plus)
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
                            .map(design::in_sight),
                    ),
                );
            }
        }
        parts.push(
            compare
                .children(self.field_notes(&FieldId::Compare, cx))
                .into_any_element(),
        );
        parts
    }

    // -----------------------------------------------------------------------
    // Wait and Stop
    // -----------------------------------------------------------------------

    fn wait_parts(
        &mut self,
        step: &WaitStep,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut parts = self.top_notes(&FieldNames::new(), cx);
        let until = matches!(step.wait, WaitFor::Until { .. });
        let mut wait =
            Self::section("workflow-step-wait-part", "How long to wait", cx).child(Self::choices(
                "workflow-step-wait-kind",
                "Wait",
                vec![
                    ("for", "For a length of time".to_owned()),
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
                wait = wait.child(self.span_field(&FieldId::WaitFor, "Wait for", "", window, cx));
            }
            WaitFor::Until { at, .. } => {
                if let Some(at) = ClockTime::from_local_time(self.zone.local(at)) {
                    let when = self.moment_field(&FieldId::WaitUntil, "Wait until", at, window, cx);
                    wait = wait.child(when);
                }
                let shown = self.step_id().and_then(|id| self.definition.find(id));
                if limit_of_its_own(&self.definition, shown).is_some() {
                    wait = wait.child(self.span_field(
                        &FieldId::WaitLimit,
                        "And never longer than",
                        "If this much time passes first, the workflow stops and says so.",
                        window,
                        cx,
                    ));
                }
            }
        }
        parts.push(
            wait.children(self.field_notes(&FieldId::WaitKind, cx))
                .into_any_element(),
        );
        parts
    }

    fn stop_parts(
        &mut self,
        step: &StopStep,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut parts = self.top_notes(&FieldNames::new(), cx);
        let message = self.text_with_results(&Owner::Message, "Message", &step.message, window, cx);
        parts.push(
            Self::section(
                "workflow-step-message-part",
                "What it says when it stops",
                cx,
            )
            .child(message)
            .into_any_element(),
        );
        parts
    }
}
