//! Notes: the workspace's `notes/**/*.md`, the durable prose agents keep.
//! Read in the app; written by agents through `uplink note`.

pub mod api;
#[cfg(feature = "ui")]
mod ui;

pub use api::Notes;
#[cfg(feature = "ui")]
pub use ui::NotesUi;
