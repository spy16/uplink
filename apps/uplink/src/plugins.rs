//! Every plugin this build carries. `[plugins]` in the config decides which
//! run.

use std::sync::Arc;

use uplink_api::Plugin;

pub fn backends() -> Vec<Arc<dyn Plugin>> {
    Vec::new()
}
