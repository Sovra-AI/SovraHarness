//! The workflow driver, driven through its own API.
//!
//! Each test starts a driver on a store and a runner the test owns, and
//! asserts on the journal the driver wrote and on what the runner saw. A
//! "restart" is a second driver on the same store; a "crash" stops the first
//! one dead at an exact point (see `workflows/support.rs`).

#[path = "workflows/support.rs"]
pub(crate) mod support;

#[path = "workflows/answers.rs"]
mod answers;
#[path = "workflows/bounds.rs"]
mod bounds;
#[path = "workflows/crashes.rs"]
mod crashes;
#[path = "workflows/damage.rs"]
mod damage;
#[path = "workflows/faults.rs"]
mod faults;
#[path = "workflows/files_seen.rs"]
mod files_seen;
#[path = "workflows/from_a_phone.rs"]
mod from_a_phone;
#[path = "workflows/history.rs"]
mod history;
#[path = "workflows/reading.rs"]
mod reading;
#[path = "workflows/refusals.rs"]
mod refusals;
#[path = "workflows/run_after_stop.rs"]
mod run_after_stop;
#[path = "workflows/standing.rs"]
mod standing;
#[path = "workflows/starting.rs"]
mod starting;
#[path = "workflows/starting_up.rs"]
mod starting_up;
#[path = "workflows/stopping.rs"]
mod stopping;
#[path = "workflows/stops_that_hold.rs"]
mod stops_that_hold;
#[path = "workflows/timers.rs"]
mod timers;
#[path = "workflows/trials.rs"]
mod trials;
#[path = "workflows/two_drivers.rs"]
mod two_drivers;
#[path = "workflows/unknown.rs"]
mod unknown;
#[path = "workflows/waiting.rs"]
mod waiting;
#[path = "workflows/whole.rs"]
mod whole;
