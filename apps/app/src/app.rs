use std::sync::Arc;

use uplink_api::{Host, Runtime};

use crate::plugins;

pub fn run() {
    let host = Arc::new(Host::load(plugins::backends()));
    let _runtime = Runtime::start(host.clone());
    let uis = {
        let host = host.clone();
        move || plugins::uis(&host)
    };
    uplink_ui::run(host, uis);
}
