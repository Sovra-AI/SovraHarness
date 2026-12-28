//! What a person did in the step editor, as checked edits.
//!
//! Everything here reads the workflow and builds [`Edit`]s for it. Nothing is
//! changed: the page that owns the editor makes the edits. A narrow edit is
//! used wherever there is one (an input, the start, the limits, a label); a
//! whole step is replaced only where no narrower edit says the change, which
//! is every change to a question, an **If**, a **Wait** and a **Stop**.

use sovra_core::workflows::{
    ActionCatalogue, ActionName, ActionSpec, AskKind, AskStep, ClockTime, Comparison, Definition,
    DoStep, Edit, IfStep, Input, Number, OnExpiry, Part, Reference, Shape, StartTime, Step, StepId,
    StopStep, Template, Value, Wanted, WaitFor, WaitStep, When, Who, earlier_results, typed_clock,
};

use super::super::step_words::{SpanUnit, join_span, shape_of, starting_inputs};
use super::parts::Owner;
use super::written;
use super::{FieldId, StepEditor};

const NOT_HERE: &str = "This step is no longer in the workflow.";
const WHOLE_NUMBER: &str = "Type a whole number, such as 10.";
/// What an **If** that has nothing to compare with yet asks for.
pub(super) const COMPARE_WITH: &str = "Compare it with what?";

/// The edit that gives `input` of `step` the folder at `location`, or why
/// that folder cannot be used.
pub(super) fn folder(
    definition: &Definition,
    catalogue: &ActionCatalogue,
    step: &StepId,
    input: &str,
    location: &str,
) -> Result<Vec<Edit>, String> {
    let Some(Step::Do(found)) = definition.find(step) else {
        return Err(NOT_HERE.to_owned());
    };
    let value = Value::text(location);
    let Some(wanted) = catalogue
        .get(&found.action)
        .and_then(|spec| spec.inputs.get(input))
    else {
        return Err("What this step does now has no use for that folder.".to_owned());
    };
    if let Some(why) = wanted.refuses(&value) {
        return Err(format!("That folder cannot be used, because {why}."));
    }
    Ok(vec![Edit::SetInput {
        step: step.clone(),
        input: input.to_owned(),
        give: Input::Value(value),
    }])
}

/// The edit that gives `input` of `step` the name of a file that was chosen,
/// or why a file of that name cannot be used.
pub(super) fn file(
    definition: &Definition,
    catalogue: &ActionCatalogue,
    step: &StepId,
    input: &str,
    name: &str,
) -> Result<Vec<Edit>, String> {
    let Some(Step::Do(found)) = definition.find(step) else {
        return Err(NOT_HERE.to_owned());
    };
    let value = Value::text(name);
    let refused = catalogue
        .get(&found.action)
        .and_then(|spec| spec.inputs.get(input))
        .ok_or_else(|| "What this step does now has no use for that file.".to_owned())?
        .refuses(&value);
    if let Some(why) = refused {
        return Err(format!("That file cannot be used, because {why}."));
    }
    Ok(vec![Edit::SetInput {
        step: step.clone(),
        input: input.to_owned(),
        give: Input::Value(value),
    }])
}

/// A typed value of the kind `shape` asks for.
pub(in crate::workflow_panel) fn typed_value(shape: &Shape, text: &str) -> Result<Value, String> {
    match shape {
        Shape::Text => Ok(Value::text(text)),
        Shape::Number => Number::parse(text)
            .map(Value::Number)
            .ok_or_else(|| "Type a number, such as 300 or 12.5.".to_owned()),
        Shape::YesNo => match text.trim().to_lowercase().as_str() {
            "yes" => Ok(Value::YesNo(true)),
            "no" => Ok(Value::YesNo(false)),
            _ => Err("Type yes or no.".to_owned()),
        },
        Shape::List(of) if **of == Shape::Text => Ok(Value::List(
            text.lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(Value::text)
                .collect(),
        )),
        Shape::List(_) | Shape::Record(_) => {
            Err("This cannot be typed. Use something from an earlier step.".to_owned())
        }
    }
}

/// What an input is given, as text that can hold earlier results. Plain typed
/// text counts as text with none in it yet.
pub(super) fn text_given(given: Option<&Input>) -> Template {
    match given {
        Some(Input::Template(template)) => template.clone(),
        Some(Input::Value(Value::Text(text))) => Template::plain(text.clone()),
        Some(Input::From(reference)) => Template(vec![Part::From(reference.clone())]),
        Some(Input::Value(_) | Input::Blank { .. }) | None => Template::default(),
    }
}

/// How a fixed value is written in a text box.
pub(super) fn value_text(value: &Value) -> String {
    match value {
        Value::Text(text) => text.clone(),
        Value::Number(number) => number.words(),
        Value::YesNo(true) => "yes".to_owned(),
        Value::YesNo(false) => "no".to_owned(),
        Value::List(items) => items.iter().map(value_text).collect::<Vec<_>>().join("\n"),
        Value::Record(_) => String::new(),
    }
}

/// "9:00", "14:30" or "9am" as an hour and a minute.
pub(super) fn clock(text: &str) -> Result<(u8, u8), String> {
    typed_clock(text).ok_or_else(|| "Type a time on the clock, such as 9:00 or 14:30.".to_owned())
}

/// What the comparison of an **If** is compared with, as kinds of value: the
/// kind of what it looks at, or of one item when it looks into a list.
pub(super) fn compared_shape(test: &Comparison, left: Option<&Shape>) -> Shape {
    match (test, left) {
        (Comparison::IsMoreThan { .. }, _) => Shape::Number,
        (Comparison::Contains { .. }, Some(Shape::List(of))) => (**of).clone(),
        (
            Comparison::Equals { .. } | Comparison::IsEmpty | Comparison::IsOneOf { .. },
            Some(shape @ (Shape::Number | Shape::YesNo)),
        ) => shape.clone(),
        // Words, or something whose kind is not known yet, is compared with
        // words.
        (
            Comparison::Contains { .. }
            | Comparison::Equals { .. }
            | Comparison::IsEmpty
            | Comparison::IsOneOf { .. },
            Some(Shape::Text | Shape::List(_) | Shape::Record(_)) | None,
        )
        | (Comparison::Contains { .. }, Some(Shape::Number | Shape::YesNo)) => Shape::Text,
    }
}

/// Every edit is built on the workflow with what was sent before it already
/// made (`StepEditor::ahead`). An edit that replaces a whole step would take
/// back a change to the same step that is still being saved otherwise.
impl StepEditor {
    pub(super) fn the_step(&self) -> Result<&Step, String> {
        self.step_id()
            .and_then(|step| self.ahead.find(step))
            .ok_or_else(|| NOT_HERE.to_owned())
    }

    pub(super) fn the_do(&self) -> Result<&DoStep, String> {
        match self.the_step()? {
            Step::Do(step) => Ok(step),
            Step::AskMeFirst(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_) => {
                Err(NOT_HERE.to_owned())
            }
        }
    }

    pub(super) fn spec_of(&self, step: &DoStep) -> Option<&ActionSpec> {
        self.apps.actions().get(&step.action)
    }

    /// The step shown, with `change` made to it, as the edit that replaces
    /// it. No edit when nothing changed.
    fn replaced(
        &self,
        change: impl FnOnce(&mut Step) -> Result<(), String>,
    ) -> Result<Vec<Edit>, String> {
        let was = self.the_step()?;
        let mut with = was.clone();
        change(&mut with)?;
        if with == *was {
            return Ok(Vec::new());
        }
        Ok(vec![Edit::ReplaceStep {
            step: was.id().clone(),
            with,
        }])
    }

    pub(super) fn with_ask(
        &self,
        change: impl FnOnce(&mut AskStep) -> Result<(), String>,
    ) -> Result<Vec<Edit>, String> {
        self.replaced(|step| match step {
            Step::AskMeFirst(ask) => change(ask),
            Step::Do(_) | Step::If(_) | Step::Wait(_) | Step::Stop(_) => Err(NOT_HERE.to_owned()),
        })
    }

    pub(super) fn with_if(
        &self,
        change: impl FnOnce(&mut IfStep) -> Result<(), String>,
    ) -> Result<Vec<Edit>, String> {
        self.replaced(|step| match step {
            Step::If(inner) => change(inner),
            Step::Do(_) | Step::AskMeFirst(_) | Step::Wait(_) | Step::Stop(_) => {
                Err(NOT_HERE.to_owned())
            }
        })
    }

    pub(super) fn with_wait(
        &self,
        change: impl FnOnce(&mut WaitStep) -> Result<(), String>,
    ) -> Result<Vec<Edit>, String> {
        self.replaced(|step| match step {
            Step::Wait(wait) => change(wait),
            Step::Do(_) | Step::AskMeFirst(_) | Step::If(_) | Step::Stop(_) => {
                Err(NOT_HERE.to_owned())
            }
        })
    }

    fn with_stop(
        &self,
        change: impl FnOnce(&mut StopStep) -> Result<(), String>,
    ) -> Result<Vec<Edit>, String> {
        self.replaced(|step| match step {
            Step::Stop(stop) => change(stop),
            Step::Do(_) | Step::AskMeFirst(_) | Step::If(_) | Step::Wait(_) => {
                Err(NOT_HERE.to_owned())
            }
        })
    }

    pub(super) fn set_input(&self, input: &str, give: Input) -> Result<Vec<Edit>, String> {
        let step = self.the_do()?;
        if step.inputs.get(input) == Some(&give) {
            return Ok(Vec::new());
        }
        Ok(vec![Edit::SetInput {
            step: step.id.clone(),
            input: input.to_owned(),
            give,
        }])
    }

    pub(super) fn clear_input(&self, input: &str) -> Result<Vec<Edit>, String> {
        let step = self.the_do()?;
        if !step.inputs.contains_key(input) {
            return Ok(Vec::new());
        }
        Ok(vec![Edit::ClearInput {
            step: step.id.clone(),
            input: input.to_owned(),
        }])
    }

    // -----------------------------------------------------------------------
    // Text that holds values from earlier steps
    // -----------------------------------------------------------------------

    /// What a person wrote in a text that can hold values from earlier steps.
    fn text_edit(&self, owner: &Owner, text: &str) -> Result<Vec<Edit>, String> {
        let template = written::read(text);
        match owner {
            Owner::Input(input) => self.written_input(input, template),
            Owner::Question => self.with_ask(|ask| {
                ask.question = template;
                Ok(())
            }),
            Owner::Message => self.with_stop(|stop| {
                stop.message = template;
                Ok(())
            }),
        }
    }

    /// An input that is written: plain words, words with values in them, or
    /// one value and nothing else, which is then given whole.
    fn written_input(&self, input: &str, template: Template) -> Result<Vec<Edit>, String> {
        let step = self.the_do()?;
        let wanted = self.spec_of(step).and_then(|spec| spec.inputs.get(input));
        let has_values = template
            .0
            .iter()
            .any(|part| matches!(part, Part::From(_)));
        if !has_values {
            let words: String = template
                .0
                .into_iter()
                .map(|part| match part {
                    Part::Text(words) => words,
                    Part::From(_) => String::new(),
                })
                .collect();
            if words.trim().is_empty() {
                return self.emptied(input);
            }
            let value = Value::text(words);
            if let Some(why) = wanted.and_then(|wanted| wanted.refuses(&value)) {
                return Err(format!("This cannot be used, because {why}."));
            }
            return self.set_input(input, Input::Value(value));
        }
        if let [Part::From(reference)] = template.0.as_slice() {
            let shape = wanted.map_or(Shape::Text, |wanted| wanted.shape.clone());
            let whole = earlier_results(
                &self.ahead,
                self.apps.actions(),
                &step.id,
                Some(input),
                Wanted::Fill(&shape),
            )
            .into_iter()
            .flat_map(|step| step.fields)
            .any(|field| field.reference == *reference);
            if whole || step.inputs.get(input) == Some(&Input::From(reference.clone())) {
                return self.set_input(input, Input::From(reference.clone()));
            }
        }
        self.set_input(input, Input::Template(template))
    }

    // -----------------------------------------------------------------------
    // A Do step
    // -----------------------------------------------------------------------

    /// The step with another action. Returns the edit and what it kept.
    pub(super) fn action_changed(
        &self,
        action: &ActionName,
    ) -> (Result<Vec<Edit>, String>, Option<String>) {
        let step = match self.the_do() {
            Ok(step) => step,
            Err(why) => return (Err(why), None),
        };
        if step.action == *action {
            return (Ok(Vec::new()), None);
        }
        let Some(spec) = self.apps.actions().get(action) else {
            return (
                Err("That is not there any more. Choose something else.".to_owned()),
                None,
            );
        };
        let (inputs, kept) = starting_inputs(spec, Some((step, self.spec_of(step))));
        let notice = if kept.is_empty() {
            "Nothing this step was given fits what it does now, so every part is blank for you \
             to fill in."
                .to_owned()
        } else {
            format!(
                "Kept what still fits: {}. Every other part is blank for you to fill in.",
                kept.join(", ")
            )
        };
        let with = Step::Do(DoStep {
            id: step.id.clone(),
            action: action.clone(),
            connection: spec.connection,
            inputs,
        });
        (
            Ok(vec![Edit::ReplaceStep {
                step: step.id.clone(),
                with,
            }]),
            Some(notice),
        )
    }

    fn typed_input(&self, input: &str, text: &str) -> Result<Vec<Edit>, String> {
        let step = self.the_do()?;
        let wanted = self.spec_of(step).and_then(|spec| spec.inputs.get(input));
        if text.trim().is_empty() {
            return self.emptied(input);
        }
        let shape = wanted.map_or(Shape::Text, |wanted| wanted.shape.clone());
        let value = typed_value(&shape, text)?;
        if let Some(why) = wanted.and_then(|wanted| wanted.refuses(&value)) {
            return Err(format!("This cannot be used, because {why}."));
        }
        self.set_input(input, Input::Value(value))
    }

    // -----------------------------------------------------------------------
    // An If
    // -----------------------------------------------------------------------

    /// The kind of value the **If** shown looks at, when that can be told.
    pub(super) fn looked_at_shape(&self, step: &IfStep) -> Option<Shape> {
        shape_of(&self.definition, self.apps.actions(), &step.id, &step.left)
    }

    /// The **If** looking at another earlier result. Its comparison is kept
    /// when it still fits what is looked at, and is "is empty" otherwise.
    pub(super) fn look_at(&self, reference: &Reference) -> Result<Vec<Edit>, String> {
        let id = self.step_id().cloned().ok_or_else(|| NOT_HERE.to_owned())?;
        let shape = shape_of(&self.ahead, self.apps.actions(), &id, reference);
        self.with_if(|step| {
            step.left = reference.clone();
            let fits = |value: &Input, wanted: &Shape| match value {
                Input::Value(value) => value.fits(wanted),
                Input::From(_) | Input::Template(_) | Input::Blank { .. } => true,
            };
            let keeps = match (&step.test, &shape) {
                (Comparison::IsEmpty, _) | (_, None) => true,
                (Comparison::Equals { value }, Some(shape)) => fits(value, shape),
                (Comparison::Contains { value }, Some(Shape::Text)) => fits(value, &Shape::Text),
                (Comparison::Contains { value }, Some(Shape::List(of))) => fits(value, of),
                (Comparison::IsMoreThan { value }, Some(Shape::Number)) => {
                    fits(value, &Shape::Number)
                }
                (Comparison::Contains { .. } | Comparison::IsMoreThan { .. }, Some(_)) => false,
                (Comparison::IsOneOf { values }, Some(shape)) => {
                    values.iter().all(|value| value.fits(shape))
                }
            };
            if !keeps {
                step.test = Comparison::IsEmpty;
            }
            Ok(())
        })
    }

    // -----------------------------------------------------------------------
    // What starts the workflow, and its limits
    // -----------------------------------------------------------------------

    pub(super) fn set_when(&self, when: When) -> Vec<Edit> {
        if self.ahead.when == when {
            Vec::new()
        } else {
            vec![Edit::SetWhen { when }]
        }
    }

    fn start_time(&self) -> Result<StartTime, String> {
        match self.ahead.when {
            When::AtATime { cadence } => Ok(cadence),
            When::ByHand => Err("Choose \"At a time\" first.".to_owned()),
        }
    }

    /// The change to start once, `at` a date and a time.
    pub(super) fn start_at(&self, at: ClockTime) -> Result<Vec<Edit>, String> {
        self.start_time()?;
        self.start_edit(StartTime::OnceAt { at })
    }

    fn start_edit(&self, cadence: StartTime) -> Result<Vec<Edit>, String> {
        if let Some(fault) = cadence.fault() {
            return Err(format!("That start time cannot be used: {fault}."));
        }
        Ok(self.set_when(When::AtATime { cadence }))
    }

    // -----------------------------------------------------------------------
    // Text boxes
    // -----------------------------------------------------------------------

    /// The length of time the workflow holds for `field`, when it is one. It
    /// is what the box and its unit show, so it is read from the workflow as
    /// the desk last gave it.
    pub(super) fn span_now(&self, field: &FieldId) -> u64 {
        let shown = self.step_id().and_then(|step| self.definition.find(step));
        match (field, shown) {
            (FieldId::Expires, Some(Step::AskMeFirst(ask))) => ask.expires_after_ms,
            (FieldId::ElseExpires, Some(Step::AskMeFirst(ask))) => match &ask.on_expiry {
                OnExpiry::AskSomeoneElse {
                    expires_after_ms, ..
                } => *expires_after_ms,
                OnExpiry::Refuse | OnExpiry::Skip => 0,
            },
            (FieldId::WaitFor | FieldId::WaitLimit, Some(Step::Wait(wait))) => match wait.wait {
                WaitFor::Duration { ms } => ms,
                WaitFor::Until { at_most_ms, .. } => at_most_ms,
            },
            (FieldId::Limit(limit), _) => limit.ms(&self.definition.limits).unwrap_or(0),
            _ => 0,
        }
    }

    /// The unit `field` is typed in: the one the person chose, or the largest
    /// that holds what the workflow has as a whole number.
    pub(super) fn unit_now(&self, field: &FieldId) -> SpanUnit {
        self.unit(field, self.span_now(field))
    }

    /// The edits for what a person typed into `field`, or why it cannot be
    /// used. No edits when it is what the workflow already holds.
    pub(super) fn edits_for(&self, field: &FieldId, text: &str) -> Result<Vec<Edit>, String> {
        let span = || join_span(text, self.unit_now(field)).ok_or_else(|| WHOLE_NUMBER.to_owned());
        match field {
            FieldId::Typed(input) => self.typed_input(input, text),
            FieldId::Ask(input) => self.set_input(
                input,
                Input::Blank {
                    ask: text.trim().to_owned(),
                },
            ),
            FieldId::Text(owner) => self.text_edit(owner, text),
            FieldId::Choice(at) => self.with_ask(|ask| {
                if let AskKind::Choice { options } = &mut ask.answer
                    && let Some(option) = options.get_mut(*at)
                {
                    text.trim().clone_into(option);
                }
                Ok(())
            }),
            FieldId::FormLabel(at) => self.with_ask(|ask| {
                if let AskKind::Form { fields } = &mut ask.answer {
                    self.ahead.word_detail(&ask.id, fields, *at, text.trim());
                }
                Ok(())
            }),
            FieldId::WhoName => self.with_ask(|ask| {
                ask.who = vec![Who::Person {
                    name: text.trim().to_owned(),
                }];
                Ok(())
            }),
            FieldId::Expires => {
                let ms = span()?;
                self.with_ask(|ask| {
                    ask.expires_after_ms = ms;
                    Ok(())
                })
            }
            FieldId::ElseName => self.with_ask(|ask| {
                if let OnExpiry::AskSomeoneElse { who, .. } = &mut ask.on_expiry {
                    *who = vec![Who::Person {
                        name: text.trim().to_owned(),
                    }];
                }
                Ok(())
            }),
            FieldId::ElseExpires => {
                let ms = span()?;
                self.with_ask(|ask| {
                    if let OnExpiry::AskSomeoneElse {
                        expires_after_ms, ..
                    } = &mut ask.on_expiry
                    {
                        *expires_after_ms = ms;
                    }
                    Ok(())
                })
            }
            // With nothing to compare with, it is there to be filled in.
            FieldId::CompareValue if text.trim().is_empty() => self.with_if(|step| {
                let value = Input::Blank {
                    ask: COMPARE_WITH.to_owned(),
                };
                step.test = match &step.test {
                    Comparison::Equals { .. } => Comparison::Equals { value },
                    Comparison::Contains { .. } => Comparison::Contains { value },
                    Comparison::IsMoreThan { .. } => Comparison::IsMoreThan { value },
                    Comparison::IsEmpty | Comparison::IsOneOf { .. } => return Ok(()),
                };
                Ok(())
            }),
            FieldId::CompareValue => self.with_if(|step| {
                let left = shape_of(&self.ahead, self.apps.actions(), &step.id, &step.left);
                let value = Input::Value(typed_value(
                    &compared_shape(&step.test, left.as_ref()),
                    text,
                )?);
                step.test = match &step.test {
                    Comparison::Equals { .. } => Comparison::Equals { value },
                    Comparison::Contains { .. } => Comparison::Contains { value },
                    Comparison::IsMoreThan { .. } => Comparison::IsMoreThan { value },
                    Comparison::IsEmpty | Comparison::IsOneOf { .. } => return Ok(()),
                };
                Ok(())
            }),
            FieldId::OneOf(at) => self.with_if(|step| {
                let left = shape_of(&self.ahead, self.apps.actions(), &step.id, &step.left);
                let value = typed_value(&compared_shape(&step.test, left.as_ref()), text)?;
                if let Comparison::IsOneOf { values } = &mut step.test
                    && let Some(one) = values.get_mut(*at)
                {
                    *one = value;
                }
                Ok(())
            }),
            FieldId::WaitFor => {
                let ms = span()?;
                self.with_wait(|wait| {
                    wait.wait = WaitFor::Duration { ms };
                    Ok(())
                })
            }
            FieldId::WaitUntil | FieldId::OnceAt => self.set_moment(self.moment(text)?),
            FieldId::AtTime => self.at_time(text),
            FieldId::WaitLimit => {
                let ms = span()?;
                self.with_wait(|wait| {
                    if let WaitFor::Until { at_most_ms, .. } = &mut wait.wait {
                        *at_most_ms = ms;
                    }
                    Ok(())
                })
            }
            FieldId::Clock => {
                let (hour, minute) = clock(text)?;
                self.start_edit(match self.start_time()? {
                    StartTime::Daily { .. } => StartTime::Daily { hour, minute },
                    StartTime::Weekdays { .. } => StartTime::Weekdays { hour, minute },
                    StartTime::Weekly { weekday, .. } => StartTime::Weekly {
                        weekday,
                        hour,
                        minute,
                    },
                    other @ (StartTime::EveryHours { .. }
                    | StartTime::EveryMinutes { .. }
                    | StartTime::EveryFor { .. }
                    | StartTime::Once { .. }
                    | StartTime::OnceAt { .. }) => other,
                })
            }
            FieldId::Every => {
                let count: u32 = text.trim().parse().map_err(|_| WHOLE_NUMBER.to_owned())?;
                self.start_edit(match self.start_time()? {
                    StartTime::EveryHours { .. } => StartTime::EveryHours { hours: count },
                    StartTime::EveryMinutes { .. } => StartTime::EveryMinutes { minutes: count },
                    other @ (StartTime::Daily { .. }
                    | StartTime::Weekdays { .. }
                    | StartTime::Weekly { .. }
                    | StartTime::EveryFor { .. }
                    | StartTime::Once { .. }
                    | StartTime::OnceAt { .. }) => other,
                })
            }
            FieldId::Limit(limit) => {
                let mut limits = self.ahead.limits;
                let unit = limit.ms(&limits).map(|_| self.unit_now(field));
                limit.set(&mut limits, text, unit)?;
                if limits == self.ahead.limits {
                    return Ok(Vec::new());
                }
                Ok(self.ahead.set_run_time(limits))
            }
            FieldId::Label | FieldId::Note => {
                let step = self.step_id().cloned().ok_or_else(|| NOT_HERE.to_owned())?;
                let words = text.trim().to_owned();
                Ok(vec![match (field, words.is_empty()) {
                    (FieldId::Label, true) => Edit::ClearLabel { step },
                    (FieldId::Label, false) => Edit::SetLabel { step, label: words },
                    (_, true) => Edit::ClearNote { step },
                    (_, false) => Edit::SetNote { step, note: words },
                }])
            }
            // A search box changes nothing, and the rest are not typed into.
            FieldId::Action
            | FieldId::ActionSearch
            | FieldId::How(_)
            | FieldId::Folder(_)
            | FieldId::SourceSearch
            | FieldId::AnswerKind
            | FieldId::Who
            | FieldId::Expiry
            | FieldId::LookAt
            | FieldId::Compare
            | FieldId::WaitKind
            | FieldId::StartKind
            | FieldId::Overlap => Ok(Vec::new()),
        }
    }
}
