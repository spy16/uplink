//! Notes: the workspace's `notes/**/*.md`, the durable prose agents keep.
//! Edited in the app; agents write them through `uplink note`.

pub mod api;
#[cfg(feature = "ui")]
mod ui;

pub use api::Notes;
#[cfg(feature = "ui")]
pub use ui::NotesUi;
