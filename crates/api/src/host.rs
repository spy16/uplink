use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, anyhow};
use async_channel::Receiver;
use uplink_core::{Config, Workspace, config};

use crate::bus::{Bus, Filter};
use crate::units::Units;
use crate::{Event, Plugin, WorkspaceView};

/// Every configured workspace with its bus, and the plugins switched on.
/// Built once per process; the UI app and the CLI each hold one.
pub struct Host {
    config: Config,
    workspaces: Vec<Ws>,
    plugins: Vec<Arc<dyn Plugin>>,
    /// Where events for a workspace this host does not hold go.
    nowhere: Bus,
}

struct Ws {
    view: WorkspaceView,
    core: Workspace,
    bus: Bus,
}

impl Host {
    /// Reads `~/.uplink/config.toml`, opens each workspace it names (and the
    /// one the current directory is in), and keeps the plugins it enables.
    pub fn load(available: Vec<Arc<dyn Plugin>>) -> Self {
        let config = Config::load(None);
        let mut roots = config.workspaces();
        if let Some(here) = config::resolve_root(None)
            && !roots.iter().any(|(_, r)| config::same(r, &here))
        {
            roots.push((basename(&here), here));
        }
        let workspaces = roots
            .into_iter()
            .filter_map(|(name, root)| {
                let core = Config::load(Some(&root)).open(&root).ok()?;
                Some(Ws {
                    view: WorkspaceView { name, root },
                    core,
                    bus: Bus::default(),
                })
            })
            .collect();
        let plugins = available
            .into_iter()
            .filter(|p| {
                config
                    .plugins
                    .get(p.id())
                    .copied()
                    .unwrap_or(p.enabled_by_default())
            })
            .collect();
        Self {
            config,
            workspaces,
            plugins,
            nowhere: Bus::default(),
        }
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    pub fn workspaces(&self) -> Vec<WorkspaceView> {
        self.workspaces.iter().map(|w| w.view.clone()).collect()
    }

    /// Makes `root` a workspace: its folders, `.gitignore`, and the configured
    /// agent's instructions file and skills. Add it under `[workspaces]` in the config to use it
    /// from anywhere.
    pub fn init(root: &Path) -> Result<()> {
        Workspace::create(root)?;
        let ws = Config::load(Some(root)).open(root)?;
        ws.instruct()?;
        ws.ensure_skills(&[])?;
        Ok(())
    }

    /// The configured workspace whose root is `root`.
    pub fn at(&self, root: &Path) -> Option<String> {
        self.workspaces
            .iter()
            .find(|w| config::same(&w.view.root, root))
            .map(|w| w.view.name.clone())
    }

    /// Which workspace a command acts on: the name given, then
    /// `UPLINK_WORKSPACE`, then the one the current directory is in, then the
    /// configured default.
    pub fn resolve(&self, name: Option<&str>) -> Result<String> {
        if let Some(name) = name {
            return self
                .find(name)
                .map(|w| w.view.name.clone())
                .ok_or_else(|| anyhow!("no workspace named {name}"));
        }
        let at = config::resolve_root(None);
        at.as_deref()
            .and_then(|root| {
                self.workspaces
                    .iter()
                    .find(|w| config::same(&w.view.root, root))
            })
            .or(self.workspaces.first())
            .map(|w| w.view.name.clone())
            .ok_or_else(|| anyhow!("no workspace: add one to {}", config::base_path().display()))
    }

    /// The core API on one workspace: units, tasks, agents.
    pub fn units(&self, workspace: &str) -> Result<Units<'_>> {
        let ws = self.find_or_fail(workspace)?;
        Ok(Units::new(self, &ws.view.name, &ws.core))
    }

    /// A workspace's domain, for plugin backends.
    pub fn core(&self, workspace: &str) -> Result<&Workspace> {
        Ok(&self.find_or_fail(workspace)?.core)
    }

    pub fn plugins(&self) -> &[Arc<dyn Plugin>] {
        &self.plugins
    }

    pub fn enabled(&self, plugin: &str) -> bool {
        self.plugins.iter().any(|p| p.id() == plugin)
    }

    /// A workspace's event bus.
    pub fn bus(&self, workspace: &str) -> &Bus {
        self.find(workspace).map_or(&self.nowhere, |w| &w.bus)
    }

    /// What views redraw for, from every workspace's bus.
    pub fn subscribe(&self) -> Receiver<Event> {
        let (tx, rx) = async_channel::unbounded();
        let filter: Filter = Arc::new(Event::redraws);
        for w in &self.workspaces {
            w.bus.join(filter.clone(), tx.clone());
        }
        rx
    }

    /// Publishes `event` on its workspace's bus.
    pub fn publish(&self, event: Event) {
        self.bus(event.workspace()).publish(event);
    }

    pub fn each(&self) -> impl Iterator<Item = (&str, &Workspace)> {
        self.workspaces
            .iter()
            .map(|w| (w.view.name.as_str(), &w.core))
    }

    fn find(&self, name: &str) -> Option<&Ws> {
        self.workspaces.iter().find(|w| w.view.name == name)
    }

    fn find_or_fail(&self, name: &str) -> Result<&Ws> {
        self.find(name)
            .with_context(|| format!("no workspace named {name}"))
    }
}

fn basename(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| PathBuf::from(p).display().to_string())
}
