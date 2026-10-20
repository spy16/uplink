use std::sync::Arc;

use uplink_api::{Host, Runtime};

use crate::plugins;

pub fn run() {
    let host = Arc::new(Host::load(plugins::backends()));
    let _runtime = Runtime::start(host.clone());
    uplink_ui::run(host, plugins::uis);
}
