//! The release train: every release on its way from its merge to the end of
//! its monitoring, in `.uplink/releases/`. Units' agents register a release
//! and report its steps with `uplink release`; uplink asks them for the
//! checks. It tracks only: nothing here merges, tags or deploys.

pub mod api;
mod run;
#[cfg(feature = "ui")]
mod ui;

pub use api::Releases;
#[cfg(feature = "ui")]
pub use ui::ReleasesUi;
