#![cfg_attr(windows, windows_subsystem = "windows")]

use amarre::cli::{self, Cli};
use engine::worker::run;

fn main() {
    match cli::parse(std::env::args_os().skip(1)) {
        Cli::Worker(mode) => {
            let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
            // Tokio's stdin uses a blocking read that cannot be cancelled. Exit even if the
            // supervisor still holds the pipe open; run has already released the mounted volume.
            std::process::exit(rt.block_on(run(mode)));
        }
        #[cfg(any(target_os = "macos", windows))]
        Cli::App { background } => amarre::ui::run(background),
        _ => {
            eprintln!("Usage: amarre [--background] | --mount <profile-id> | --test <profile-id>");
            std::process::exit(2);
        }
    }
}
