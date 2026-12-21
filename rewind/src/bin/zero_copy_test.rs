use std::env;

use rewind::{command_line, logging};

fn main() -> anyhow::Result<()> {
    let _log_guard = logging::start()?;
    command_line::record_from_options(env::args().skip(1), 10, true)
}
