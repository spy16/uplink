//! A workspace's event bus. The host's watchers, the GitHub poll and the
//! plugins publish on it; views, plugins and the delivery to agents
//! subscribe, each to what it cares about.

use std::sync::{Arc, Mutex};

use async_channel::{Receiver, Sender};
use uplink_core::feedback::Reply;
use uplink_core::github;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// Units changed on disk or by a command.
    Units {
        workspace: String,
        slugs: Vec<String>,
    },
    /// Agents wrote to their transcripts.
    Activity {
        workspace: String,
        slugs: Vec<String>,
    },
    /// What GitHub says about the workspace's PRs changed.
    Prs { workspace: String },
    /// A plugin's data changed in a workspace.
    Plugin {
        workspace: String,
        plugin: &'static str,
    },
    /// Something happened on a PR, issue or run the workspace follows.
    Github {
        workspace: String,
        event: github::Event,
    },
    /// A message in a Slack thread a unit watches.
    Slack { workspace: String, reply: Reply },
}

/// What a subscriber wants to hear.
pub type Filter = Arc<dyn Fn(&Event) -> bool + Send + Sync>;

impl Event {
    pub fn workspace(&self) -> &str {
        match self {
            Event::Units { workspace, .. }
            | Event::Activity { workspace, .. }
            | Event::Prs { workspace }
            | Event::Plugin { workspace, .. }
            | Event::Github { workspace, .. }
            | Event::Slack { workspace, .. } => workspace,
        }
    }

    /// Whether it may change what unit `slug` shows.
    pub fn touches(&self, slug: &str) -> bool {
        match self {
            Event::Units { slugs, .. } | Event::Activity { slugs, .. } => {
                slugs.iter().any(|s| s == slug)
            }
            Event::Prs { .. } => true,
            Event::Plugin { .. } | Event::Github { .. } | Event::Slack { .. } => false,
        }
    }

    /// Whether a view redraws for it: everything but news on its way to an
    /// agent.
    pub fn redraws(&self) -> bool {
        !matches!(self, Event::Github { .. } | Event::Slack { .. })
    }
}

#[derive(Default)]
pub struct Bus {
    subscribers: Mutex<Vec<(Filter, Sender<Event>)>>,
}

impl Bus {
    /// Everything published from now on that `filter` keeps.
    pub fn subscribe(
        &self,
        filter: impl Fn(&Event) -> bool + Send + Sync + 'static,
    ) -> Receiver<Event> {
        let (tx, rx) = async_channel::unbounded();
        self.join(Arc::new(filter), tx);
        rx
    }

    pub fn publish(&self, event: Event) {
        self.lock()
            .retain(|(keep, tx)| !keep(&event) || tx.try_send(event.clone()).is_ok());
    }

    pub(crate) fn join(&self, filter: Filter, tx: Sender<Event>) {
        self.lock().push((filter, tx));
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<(Filter, Sender<Event>)>> {
        self.subscribers.lock().unwrap_or_else(|e| e.into_inner())
    }
}
