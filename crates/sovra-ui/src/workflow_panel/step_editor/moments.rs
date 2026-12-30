//! A box for a date and a time. It is typed the way people write one, or
//! chosen: the day on a calendar, and the time in a box of its own.

use gpui_kit::component::calendar::Date;
use gpui_kit::component::date_picker::{DatePicker, DatePickerEvent, DatePickerState, DateTime};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, TestSupportExt as _, Window, div,
};
use sovra_core::workflows::{
    ClockTime, Edit, StartTime, Step, WaitFor, When, typed_clock, typed_moment,
};

use super::{EditorSubject, FieldId, Key, StepEditor};
use crate::design;

/// How a day goes to the calendar and comes back from it.
const DAY: &str = "%Y-%m-%d";

/// The calendar beside the box that is shown.
pub(super) struct DayPicker {
    of: Key,
    state: Entity<DatePickerState>,
    _events: Subscription,
}

/// The day and the time of `at`, as `2026-12-08` and `09:00`.
fn parts(at: ClockTime) -> (String, String) {
    let words = at.words();
    let (day, time) = words.split_once('T').unwrap_or((&words, ""));
    (day.to_owned(), time.to_owned())
}

/// "9:00": the time of `at` as a person writes it.
fn time_text(at: ClockTime) -> String {
    let (_, time) = parts(at);
    typed_clock(&time).map_or(time, |(hour, minute)| format!("{hour}:{minute:02}"))
}

impl StepEditor {
    /// A date and a time that was typed.
    pub(super) fn moment(&self, text: &str) -> Result<ClockTime, String> {
        typed_moment(text, self.zone.local(self.now)).map_err(|fault| fault.words().to_owned())
    }

    /// The moment the part on screen waits for or starts at, when it has one.
    fn moment_now(&self) -> Option<ClockTime> {
        if self.subject == Some(EditorSubject::When) {
            let When::AtATime {
                cadence: StartTime::OnceAt { at },
            } = self.ahead.when
            else {
                return None;
            };
            return Some(at);
        }
        let Ok(Step::Wait(wait)) = self.the_step() else {
            return None;
        };
        let WaitFor::Until { at, .. } = wait.wait else {
            return None;
        };
        ClockTime::from_local_time(self.zone.local(at))
    }

    /// The change to another moment, for the part on screen.
    pub(super) fn set_moment(&self, at: ClockTime) -> Result<Vec<Edit>, String> {
        if self.subject == Some(EditorSubject::When) {
            return self.start_at(at);
        }
        let instant = at
            .local_time()
            .map(|local| self.zone.instant(local))
            .ok_or_else(|| "That is not a date Sovra can use.".to_owned())?;
        self.with_wait(|wait| {
            let at_most_ms = match wait.wait {
                WaitFor::Until { at_most_ms, .. } => at_most_ms,
                WaitFor::Duration { .. } => self.ahead.limits.run_time_ms,
            };
            wait.wait = WaitFor::Until {
                at: instant,
                at_most_ms,
            };
            Ok(())
        })
    }

    /// The same day at the time that was typed in the box for the time.
    pub(super) fn at_time(&self, text: &str) -> Result<Vec<Edit>, String> {
        let (hour, minute) = super::edits::clock(text)?;
        let gone = || "There is no day to go with that time.".to_owned();
        let (day, _) = parts(self.moment_now().ok_or_else(gone)?);
        let at = ClockTime::parse(&format!("{day}T{hour:02}:{minute:02}")).ok_or_else(gone)?;
        self.set_moment(at)
    }

    /// A day was chosen on the calendar beside `field`. The time stays, and
    /// what was typed in the box and not saved goes: this was chosen after it.
    fn day_chosen(&mut self, field: &FieldId, chosen: DateTime, cx: &mut Context<Self>) {
        let (Some(day), Some(now)) = (chosen.format(DAY), self.moment_now()) else {
            return;
        };
        let (_, time) = parts(now);
        let built = ClockTime::parse(&format!("{day}T{time}"))
            .ok_or_else(|| "That is not a date Sovra can use.".to_owned())
            .and_then(|at| self.set_moment(at));
        let part = self.subject_key();
        self.let_go(&part, field);
        self.send_or_say(field, built, cx);
    }

    /// The box for a date and a time, and under it the calendar and the box
    /// for the time.
    pub(super) fn moment_field(
        &mut self,
        field: &FieldId,
        label: &str,
        at: ClockTime,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = design::tokens(cx);
        let zone = self.zone.label(self.now);
        let typed = self.text_field(
            field,
            label,
            &format!("Such as \"tomorrow 9am\" or \"8 Dec 9:00\". Times are in {zone}."),
            &at.said(),
            "8 December 2026 at 9:00",
            window,
            cx,
        );
        let day = self.day_picker(field, at, window, cx);
        let time = self.text_field(
            &FieldId::AtTime,
            "Time",
            "",
            &time_text(at),
            "9:00",
            window,
            cx,
        );
        let dom = field.dom();
        v_flex()
            .w_full()
            .min_w_0()
            .gap(t.space.small)
            .child(typed)
            .child(
                h_flex()
                    .id(SharedString::from(format!("{dom}-choose")))
                    .test_support()
                    .role(Role::Group)
                    .aria_label("Or choose the day and the time")
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .items_start()
                    .gap(t.space.small)
                    .child(
                        v_flex()
                            .flex_1()
                            .flex_basis(t.layout.card_min_width)
                            .min_w_0()
                            .gap(t.space.hair)
                            .child(Self::label("Or choose the day", cx))
                            .child(
                                div()
                                    .id(SharedString::from(format!("{dom}-day")))
                                    .test_support()
                                    .role(Role::Group)
                                    .aria_label("The day, on a calendar")
                                    .w_full()
                                    .min_w_0()
                                    .child(DatePicker::new(&day)),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .flex_basis(t.layout.filter_width)
                            .min_w_0()
                            .child(time),
                    ),
            )
            .into_any_element()
    }

    /// The calendar of `field`, showing the day the workflow holds.
    fn day_picker(
        &mut self,
        field: &FieldId,
        at: ClockTime,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<DatePickerState> {
        let key = self.key(field);
        if self.day_picker.as_ref().is_none_or(|known| known.of != key) {
            let state = cx.new(|cx| {
                let state = DatePickerState::new(window, cx).date_format("%-d %B %Y");
                // The library names its days with another crate's type, which
                // is read from its name.
                match "Monday".parse() {
                    Ok(monday) => state.first_day_of_week(monday),
                    Err(_) => state,
                }
            });
            let of = field.clone();
            let events = cx.subscribe(&state, move |this, _, event: &DatePickerEvent, cx| {
                let DatePickerEvent::Change(chosen) = event;
                this.day_chosen(&of, *chosen, cx);
            });
            self.day_picker = Some(DayPicker {
                of: key.clone(),
                state,
                _events: events,
            });
        }
        let state = self
            .day_picker
            .as_ref()
            .map(|known| known.state.clone())
            .expect("it was made just now");
        // A day that was chosen and is still being saved stays on it.
        let is_on_its_way = self.sent.iter().any(|sent| sent.from == key);
        let (day, _) = parts(at);
        let shows = state.read(cx).date_time().format(DAY);
        if !is_on_its_way && shows.as_deref() != Some(day.as_str()) {
            state.update(cx, |state, cx| {
                state.set_date(Date::Single(day.parse().ok()), window, cx);
            });
        }
        state
    }
}
