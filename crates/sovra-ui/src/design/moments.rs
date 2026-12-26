//! One clock for everything that moves by itself.
//!
//! GPUI redraws a view, with everything around it, for each step of an animation in
//! it, and each animation keeps its own time. Three turning icons on a page used to
//! build that page ninety times a second. Here a view says when it next looks
//! different; views due at the same moment are redrawn together, and nothing runs
//! while nothing on screen moves.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui_kit::{App, EntityId, Global, Task};

struct Moments {
    start: Instant,
    due: HashMap<EntityId, Instant>,
    /// The timer for the earliest moment.
    timer: Option<(Instant, Task<()>)>,
}

impl Global for Moments {}

fn moments(cx: &mut App) -> &mut Moments {
    if !cx.has_global::<Moments>() {
        cx.set_global(Moments {
            start: cx.background_executor().now(),
            due: HashMap::new(),
            timer: None,
        });
    }
    cx.global_mut::<Moments>()
}

/// Which step of `period`, cut at `steps`, is showing now, the same for everything on
/// screen that asks. `view` is redrawn when the next one begins, so ask on every draw.
/// The first step shows for good while the person asked for reduced motion.
pub(super) fn step(view: EntityId, period: Duration, steps: u32, cx: &mut App) -> u32 {
    if cx.reduce_motion() || period.is_zero() || steps == 0 {
        return 0;
    }
    redraw_at_next(view, period / steps, cx);
    showing(period, steps, cx)
}

/// Which step of `period`, cut at `steps`, is showing now, without asking to be
/// redrawn. For something that rests: ask for the moment it really changes.
pub(super) fn showing(period: Duration, steps: u32, cx: &mut App) -> u32 {
    let step = gone(cx) / (period / steps).as_nanos().max(1);
    u32::try_from(step % u128::from(steps)).unwrap_or(0)
}

/// Nanoseconds since the clock started.
fn gone(cx: &mut App) -> u128 {
    let now = cx.background_executor().now();
    now.duration_since(moments(cx).start).as_nanos()
}

/// Redraws `view` when the next of the moments `apart` comes, together with whatever
/// else moves then.
pub(super) fn redraw_at_next(view: EntityId, apart: Duration, cx: &mut App) {
    let now = cx.background_executor().now();
    let apart = apart.as_nanos().max(1);
    let gone = gone(cx);
    let next = u64::try_from(apart - gone % apart).unwrap_or(u64::MAX);
    let at = now + Duration::from_nanos(next);
    let due = moments(cx).due.entry(view).or_insert(at);
    *due = at.min(*due);
    wait(cx);
}

/// Waits for the earliest moment, unless that is being waited for already.
fn wait(cx: &mut App) {
    let now = cx.background_executor().now();
    let moments = moments(cx);
    let Some(first) = moments.due.values().min().copied() else {
        return;
    };
    if moments.timer.as_ref().is_some_and(|(at, _)| *at <= first) {
        return;
    }
    let timer = cx
        .background_executor()
        .timer(first.saturating_duration_since(now));
    let task = cx.spawn(async move |cx| {
        timer.await;
        cx.update(ring);
    });
    self::moments(cx).timer = Some((first, task));
}

/// Redraws every view whose moment has come. Each asks again while it is drawn, if it
/// is still on screen and still moves.
fn ring(cx: &mut App) {
    let now = cx.background_executor().now();
    let moments = moments(cx);
    moments.timer = None;
    let mut views = Vec::new();
    moments.due.retain(|view, at| {
        let waits = *at > now;
        if !waits {
            views.push(*view);
        }
        waits
    });
    wait(cx);
    for view in views {
        cx.notify(view);
    }
}
