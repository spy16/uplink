use std::sync::Mutex;

use async_channel::{Receiver, Sender};

/// Something a view may need to redraw for.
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
}

impl Event {
    pub fn workspace(&self) -> &str {
        match self {
            Event::Units { workspace, .. }
            | Event::Activity { workspace, .. }
            | Event::Prs { workspace }
            | Event::Plugin { workspace, .. } => workspace,
        }
    }

    /// Whether it may change what unit `slug` shows.
    pub fn touches(&self, slug: &str) -> bool {
        match self {
            Event::Units { slugs, .. } | Event::Activity { slugs, .. } => {
                slugs.iter().any(|s| s == slug)
            }
            Event::Prs { .. } => true,
            Event::Plugin { .. } => false,
        }
    }
}

#[derive(Default)]
pub(crate) struct Bus {
    subscribers: Mutex<Vec<Sender<Event>>>,
}

impl Bus {
    pub fn subscribe(&self) -> Receiver<Event> {
        let (tx, rx) = async_channel::unbounded();
        self.lock().push(tx);
        rx
    }

    pub fn publish(&self, event: Event) {
        self.lock().retain(|tx| tx.try_send(event.clone()).is_ok());
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<Sender<Event>>> {
        self.subscribers.lock().unwrap_or_else(|e| e.into_inner())
    }
}
