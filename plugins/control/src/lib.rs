//! Control: the workspace's standing agent, with no unit behind it. Kept up
//! on the host's tick, pinned in the sidebar, and told things from the
//! palette.

pub mod api;
#[cfg(feature = "ui")]
mod ui;

pub use api::Control;
#[cfg(feature = "ui")]
pub use ui::ControlUi;
