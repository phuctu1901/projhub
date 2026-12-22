mod actions;
mod analyzer;
mod brain;
mod card;
mod cli;
mod config;
mod gui;
mod hub;
mod infra;
mod inventory;
mod live;
mod notes;
mod scanner;
mod server;
mod store;
mod suites;

use clap::Parser;
use cli::Cli;
use config::AppConfig;

fn main() {
    let cfg = AppConfig::load();
    let parsed = Cli::parse();

    let res = match parsed.command {
        None => gui::launch_desktop_app(cfg),
        Some(cmd) => cli::run_cli_command(cfg, cmd),
    };

    if let Err(err) = res {
        eprintln!("[ERROR] {err}");
        std::process::exit(1);
    }
}
