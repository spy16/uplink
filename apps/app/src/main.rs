//! Uplink.app: the plugin host's window, and the background runtime that
//! watches workspaces and ticks, as threads in this one process.

mod app;
mod plugins;

fn main() {
    app::run();
}
