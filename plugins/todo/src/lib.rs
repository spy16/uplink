//! Todo: what the person has to do and when they can do it, in
//! `.uplink/todo/todo.toml`. Agents add to it with `uplink todo add`; the
//! person works through it on its screen.

pub mod api;
mod line;
mod run;
#[cfg(feature = "ui")]
mod ui;

pub use api::Todos;
#[cfg(feature = "ui")]
pub use ui::TodoUi;
