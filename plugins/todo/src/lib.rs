//! Todo: what the person has to do and when they can do it, in
//! `.uplink/todo/todo.toml`. Agents add to it with `uplink todo add`; the
//! person works through it on its screen.

pub mod api;

pub use api::Todos;
