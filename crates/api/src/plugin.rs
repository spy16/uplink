//! What a plugin's backend gives the host.

use std::sync::Arc;

use uplink_core::Workspace;

use crate::{Host, Row};

/// A feature beyond units and their agents: reviews, schedules, notes,
/// control. Each method has a default, so a plugin implements only what it
/// adds. Methods run on the host's threads, never the UI's.
pub trait Plugin: Send + Sync + 'static {
    /// Stable, used in config (`[plugins] <id> = false`) and in row ids.
    fn id(&self) -> &'static str;

    fn enabled_by_default(&self) -> bool {
        true
    }

    /// One pass of background work on a workspace, on the host's tick.
    /// Returns whether anything it shows changed.
    fn tick(&self, _ws: &Workspace) -> bool {
        false
    }

    /// Rows it puts on a workspace's board.
    fn rows(&self, _ws: &Workspace) -> Vec<Row> {
        Vec::new()
    }

    /// Folders under the workspace root whose changes it shows.
    fn watches(&self) -> &[&'static str] {
        &[]
    }

    /// Long-lived work of its own, such as a connection; called once when the
    /// app's runtime starts. Spawns its own thread and returns.
    fn start(&self, _host: &Arc<Host>) {}

    /// Skills it gives every workspace's agents, as (name, `SKILL.md`). The
    /// name starts with `uplink-`, so switching the plugin off removes it.
    fn skills(&self) -> &[(&'static str, &'static str)] {
        &[]
    }
}
