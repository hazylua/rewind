//! rewind without a terminal, for a double click and for starting with Windows.

#![windows_subsystem = "windows"]

use std::env;
use std::process::ExitCode;

use rewind::{command_line, logging};

fn main() -> ExitCode {
    let started = logging::start().and_then(|_log_guard| {
        command_line::open(env::args().skip(1))
            .inspect_err(|error| tracing::error!("rewind ended: {error:#}"))
    });
    let Err(error) = started else { return ExitCode::SUCCESS };
    // Nobody sees what a program without a terminal prints.
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title("rewind")
        .set_description(format!("rewind can't go on: {error:#}"))
        .show();
    ExitCode::FAILURE
}
