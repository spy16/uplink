//! `uplink` with no arguments opens the app; with a verb, it is the CLI.

mod app;
mod cli;
mod plugins;

fn main() {
    if std::env::args_os().len() > 1 {
        std::process::exit(cli::run());
    }
    app::run();
}
