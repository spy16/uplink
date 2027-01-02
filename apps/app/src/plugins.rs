//! Every plugin this build carries. `[plugins]` in the config decides which
//! run; a UI half shows only when its backend is on.

use std::rc::Rc;
use std::sync::Arc;

use uplink_api::{Host, Plugin};
use uplink_ui::UiPlugin;

pub fn backends() -> Vec<Arc<dyn Plugin>> {
    vec![
        Arc::new(uplink_control::Control),
        Arc::new(uplink_reviews::Reviews::default()),
        Arc::new(uplink_notes::Notes),
        Arc::new(uplink_slack::Slack),
        Arc::new(uplink_sync::Sync),
        Arc::new(uplink_todo::Todos),
        Arc::new(uplink_releases::Releases),
    ]
}

pub fn uis(host: &Host) -> Vec<Rc<dyn UiPlugin>> {
    let all: Vec<Rc<dyn UiPlugin>> = vec![
        Rc::new(uplink_reviews::ReviewsUi),
        Rc::new(uplink_notes::NotesUi),
        Rc::new(uplink_control::ControlUi),
        Rc::new(uplink_todo::TodoUi),
        Rc::new(uplink_releases::ReleasesUi),
        Rc::new(uplink_slack::SlackUi),
        Rc::new(uplink_sync::SyncUi),
    ];
    all.into_iter().filter(|p| host.enabled(p.id())).collect()
}
