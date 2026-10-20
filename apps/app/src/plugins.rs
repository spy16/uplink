//! Every plugin this build carries. `[plugins]` in the config decides which
//! run.

use std::rc::Rc;
use std::sync::Arc;

use uplink_api::Plugin;
use uplink_ui::UiPlugin;

pub fn backends() -> Vec<Arc<dyn Plugin>> {
    Vec::new()
}

pub fn uis() -> Vec<Rc<dyn UiPlugin>> {
    Vec::new()
}
