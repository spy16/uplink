//! The host's backend: the one surface the CLI and the UI talk to.
//!
//! The core of Uplink — units, their tasks and their agent sessions — is
//! served by [`units`]. Everything else is a [`Plugin`] that the [`Host`]
//! runs when the config switches it on. Views are plain data, so whatever
//! draws them never sees `uplink_core`.

mod bus;
mod host;
mod plugin;
#[cfg(feature = "runtime")]
mod runtime;
pub mod units;
mod view;

pub use bus::{Bus, Event};
pub use host::Host;
pub use plugin::Plugin;
#[cfg(feature = "runtime")]
pub use runtime::Runtime;
pub use view::*;

/// The domain, for plugin backends. Views and UI never reach for it.
pub use uplink_core as core;
