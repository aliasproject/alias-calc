//! Alias Calc: a tiny, instant calculator for aliasOS.
//!
//! One thread, no toolkit, no GPU: a plain Wayland client that draws on the
//! CPU into a shared-memory buffer and sleeps until something happens.

mod a11y;
mod cli;
mod clipboard;
mod engine;
#[cfg(feature = "libdecor")]
mod frame;
#[cfg(not(feature = "libdecor"))]
mod handoff;
mod input;
mod png;
mod render;
mod textsize;
mod theme;
mod tokens;
mod trace;
mod ui;
mod window;

use std::process::ExitCode;

fn main() -> ExitCode {
    trace::start();
    match std::env::args().nth(1).as_deref() {
        Some("--version" | "-V") => {
            println!("alias-calc {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Some("--help" | "-h") => {
            println!("{}", cli::USAGE);
            return ExitCode::SUCCESS;
        }
        // Calculations and pictures without a window, for scripts and agents.
        Some("--keys" | "--eval" | "--json" | "--render" | "--size" | "--theme") => {
            return cli::run(std::env::args().skip(1));
        }
        Some(other) => {
            eprintln!("alias-calc: unknown argument {other:?} (try --help)");
            return ExitCode::from(2);
        }
        None => {}
    }

    match window::run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("alias-calc: {err}");
            ExitCode::FAILURE
        }
    }
}
