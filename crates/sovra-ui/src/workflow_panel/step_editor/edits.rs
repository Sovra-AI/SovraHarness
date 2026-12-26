//! What a person did in the step editor, as checked edits.
//!
//! Everything here reads the workflow and builds [`Edit`]s for it. Nothing is
//! changed: the page that owns the editor makes the edits. A narrow edit is
//! used wherever there is one (an input, the start, the limits, a label); a
//! whole step is replaced only where no narrower edit says the change, which
//! is every change to a question, an **If**, a **Wait** and a **Stop**.

use sovra_core::workflows::{
    ActionCatalogue, ActionName, ActionSpec, AskKind, AskStep, ClockTime, Comparison, Definition,
    DoStep, Edit, FieldKind, FormField, IfStep, Input, Number, OnExpiry, Reference, Shape,
    StartTime, Step, StepId, StopStep, Template, Value, WaitFor, WaitStep, When, Who,
};
use sovra_core::{LocalZone, Timestamp};

use super::super::step_words::{SpanUnit, join_span, shape_of, starting_inputs};
use super::parts::{Owner, Piece, moved, pieces_of, template_of, without};
use super::{FieldId, StepEditor};

const NOT_HERE: &str = "This step is no longer in the workflow.";
const WHOLE_NUMBER: &str = "Type a whole number, such as 10.";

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
        Some(Input::Value(_) | Input::From(_) | Input::Blank { .. }) | None => Template::default(),
    }
}

/// How a fixed value is written in a text box.
pub(super) fn value_text(value: &Value) -> String {
    match value {
        Value::Text(text) => text.clone(),
        Value::Number(number) => number.words(),
        Value::YesNo(true) => "yes".to_owned(),
        Value::YesNo(false) => "no".to_owned(),
        Value::List(_) | Value::Record(_) => String::new(),
    }
}

/// "9:00" or "14:30" as an hour and a minute.
pub(super) fn clock(text: &str) -> Result<(u8, u8), String> {
    let wrong = || "Type a time on the clock, such as 9:00 or 14:30.".to_owned();
    let (hour, minute) = match text.trim().split_once(':') {
        Some((hour, minute)) => (hour, minute),
        None => (text.trim(), "0"),
    };
    let hour: u8 = hour.trim().parse().map_err(|_| wrong())?;
    let minute: u8 = minute.trim().parse().map_err(|_| wrong())?;
    if hour > 23 || minute > 59 {
        return Err(wrong());
    }
    Ok((hour, minute))
}

/// "2026-12-08 09:00" as a date and a time on the clock.
pub(super) fn moment(text: &str) -> Result<ClockTime, String> {
    let wrong = || "Write the date and time like 2026-12-08 09:00.".to_owned();
    let (date, time) = text.trim().split_once([' ', 'T']).ok_or_else(wrong)?;
    let (hour, minute) = clock(time).map_err(|_| wrong())?;
    let found =
        ClockTime::parse(&format!("{}T{hour:02}:{minute:02}", date.trim())).ok_or_else(wrong)?;
    if found.local_time().is_none() {
        return Err("That is not a date Sovra can use.".to_owned());
    }
    Ok(found)
}

/// A date and time as a text box writes it: "2026-12-08 09:00".
pub(super) fn moment_text(at: ClockTime) -> String {
    at.words().replace('T', " ")
}

/// An instant on the person's own clock, as a text box writes it.
pub(super) fn instant_text(zone: &LocalZone, at: Timestamp) -> String {
    ClockTime::from_local_time(zone.local(at)).map_or_else(String::new, moment_text)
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
        self.catalogue.get(&step.action)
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

    pub(super) fn input_from(
        &self,
        input: &str,
        reference: &Reference,
    ) -> Result<Vec<Edit>, String> {
        self.set_input(input, Input::From(reference.clone()))
    }

    // -----------------------------------------------------------------------
    // Text that holds earlier results
    // -----------------------------------------------------------------------

    /// The text `owner` names, for building an edit on.
    pub(super) fn template_at(&self, owner: &Owner) -> Result<Template, String> {
        Ok(match (owner, self.the_step()?) {
            (Owner::Input(input), Step::Do(step)) => text_given(step.inputs.get(input)),
            (Owner::Question, Step::AskMeFirst(step)) => step.question.clone(),
            (Owner::Message, Step::Stop(step)) => step.message.clone(),
            (Owner::Input(_) | Owner::Question | Owner::Message, _) => {
                return Err(NOT_HERE.to_owned());
            }
        })
    }

    fn template_edit(&self, owner: &Owner, template: Template) -> Result<Vec<Edit>, String> {
        match owner {
            Owner::Input(input) => self.set_input(input, Input::Template(template)),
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

    pub(super) fn piece_added(
        &self,
        owner: &Owner,
        reference: &Reference,
    ) -> Result<Vec<Edit>, String> {
        let mut pieces = pieces_of(&self.template_at(owner)?);
        // Two results with nothing between them would run into one word.
        if let [.., Piece::From(_), Piece::Words(words)] = pieces.as_mut_slice()
            && words.is_empty()
        {
            words.push(' ');
        }
        pieces.push(Piece::From(reference.clone()));
        self.template_edit(owner, template_of(&pieces))
    }

    pub(super) fn piece_moved(
        &self,
        owner: &Owner,
        chip: usize,
        earlier: bool,
    ) -> Result<Vec<Edit>, String> {
        let template = self.template_at(owner)?;
        match moved(&template, chip, earlier) {
            Some(template) => self.template_edit(owner, template),
            None if earlier => Err("It is already at the start of the text.".to_owned()),
            None => Err("It is already at the end of the text.".to_owned()),
        }
    }

    pub(super) fn piece_removed(&self, owner: &Owner, chip: usize) -> Result<Vec<Edit>, String> {
        let template = self.template_at(owner)?;
        self.template_edit(owner, without(&template, chip))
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
        let Some(spec) = self.catalogue.get(action) else {
            return (
                Err("This Sovra does not have that action.".to_owned()),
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
        if text.is_empty() {
            return match wanted {
                Some(wanted) if wanted.required => Err(
                    "This step needs this. To decide later, choose \"Leave it for later\"."
                        .to_owned(),
                ),
                Some(_) | None => self.clear_input(input),
            };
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
        shape_of(&self.definition, &self.catalogue, &step.id, &step.left)
    }

    /// The **If** looking at another earlier result. Its comparison is kept
    /// when it still fits what is looked at, and is "is empty" otherwise.
    pub(super) fn look_at(&self, reference: &Reference) -> Result<Vec<Edit>, String> {
        let id = self.step_id().cloned().ok_or_else(|| NOT_HERE.to_owned())?;
        let shape = shape_of(&self.ahead, &self.catalogue, &id, reference);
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
            FieldId::Words(owner, at) => {
                let mut pieces = pieces_of(&self.template_at(owner)?);
                let slot = pieces
                    .iter_mut()
                    .filter_map(|piece| match piece {
                        Piece::Words(words) => Some(words),
                        Piece::From(_) => None,
                    })
                    .nth(*at)
                    .ok_or_else(|| NOT_HERE.to_owned())?;
                text.clone_into(slot);
                self.template_edit(owner, template_of(&pieces))
            }
            FieldId::Choice(at) => self.with_ask(|ask| {
                if let AskKind::Choice { options } = &mut ask.answer
                    && let Some(option) = options.get_mut(*at)
                {
                    text.trim().clone_into(option);
                }
                Ok(())
            }),
            FieldId::FormName(at) | FieldId::FormLabel(at) => self.with_ask(|ask| {
                if let AskKind::Form { fields } = &mut ask.answer
                    && let Some(detail) = fields.get_mut(*at)
                {
                    if matches!(field, FieldId::FormName(_)) {
                        text.trim().clone_into(&mut detail.name);
                    } else {
                        text.trim().clone_into(&mut detail.label);
                    }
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
            FieldId::CompareValue => self.with_if(|step| {
                let left = shape_of(&self.ahead, &self.catalogue, &step.id, &step.left);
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
                let left = shape_of(&self.ahead, &self.catalogue, &step.id, &step.left);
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
            FieldId::WaitUntil => {
                let at = moment(text)?
                    .local_time()
                    .map(|local| self.zone.instant(local))
                    .ok_or_else(|| "That is not a date Sovra can use.".to_owned())?;
                self.with_wait(|wait| {
                    let at_most_ms = match wait.wait {
                        WaitFor::Until { at_most_ms, .. } => at_most_ms,
                        WaitFor::Duration { ms } => ms,
                    };
                    wait.wait = WaitFor::Until { at, at_most_ms };
                    Ok(())
                })
            }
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
            FieldId::OnceAt => {
                let at = moment(text)?;
                self.start_time()?;
                self.start_edit(StartTime::OnceAt { at })
            }
            FieldId::Limit(limit) => {
                let mut limits = self.ahead.limits;
                let unit = limit.ms(&limits).map(|_| self.unit_now(field));
                limit.set(&mut limits, text, unit)?;
                if limits == self.ahead.limits {
                    return Ok(Vec::new());
                }
                Ok(vec![Edit::SetLimits { limits }])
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
            | FieldId::Pieces(_)
            | FieldId::SourceSearch
            | FieldId::AnswerKind
            | FieldId::Who
            | FieldId::Expiry
            | FieldId::LookAt
            | FieldId::Compare
            | FieldId::WaitKind
            | FieldId::StartKind
            | FieldId::Overlap
            | FieldId::Remove => Ok(Vec::new()),
        }
    }
}

/// A new detail for a question to ask for, with a name no other has.
pub(super) fn new_detail(fields: &[FormField]) -> FormField {
    let mut count = fields.len() + 1;
    loop {
        let name = format!("detail_{count}");
        if fields.iter().all(|field| field.name != name) {
            return FormField {
                name,
                label: format!("Detail {count}"),
                kind: FieldKind::Text,
            };
        }
        count += 1;
    }
}
