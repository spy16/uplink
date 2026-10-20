//! Schedules: timers in `.uplink/schedules.toml` that run a shell command.
//! Due entries run on the host's tick; a failed run is on you until it
//! runs clean.

pub mod api;
#[cfg(feature = "ui")]
mod ui;

pub use api::Schedules;
#[cfg(feature = "ui")]
pub use ui::SchedulesUi;
