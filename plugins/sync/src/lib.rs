//! Sync: a workspace with `[git] sync` set commits, rebases and pushes itself
//! on that interval, and says how the last pass went in the status bar.

pub mod api;
#[cfg(feature = "ui")]
mod ui;

pub use api::Sync;
#[cfg(feature = "ui")]
pub use ui::SyncUi;
