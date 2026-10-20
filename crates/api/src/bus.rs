use std::sync::Mutex;

use async_channel::{Receiver, Sender};

/// Something a view may need to redraw for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// A workspace's units changed on disk or by a command.
    Units(String),
    /// An agent wrote to its transcript.
    Activity(String),
    /// A plugin's data changed in a workspace.
    Plugin {
        workspace: String,
        plugin: &'static str,
    },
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
