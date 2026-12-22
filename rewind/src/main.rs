use std::env;

use anyhow::bail;
use rewind::{app, capture, command_line, logging};

fn main() -> anyhow::Result<()> {
    let _log_guard = logging::start()?;
    let mut arguments = env::args().skip(1);
    match arguments.next().as_deref() {
        Some("list") => {
            for (title, _) in capture::list_windows()? {
                println!("{title}");
            }
            Ok(())
        }
        Some("quit") => app::quit(),
        Some("run") => command_line::buffer_from_options(arguments),
        Some("record") => command_line::record_from_options(arguments, 60, false),
        None => command_line::open(arguments),
        _ => bail!(command_line::usage()),
    }
}
