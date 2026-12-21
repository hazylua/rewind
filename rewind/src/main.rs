use std::env;

use anyhow::bail;
use rewind::{app, capture, command_line, logging};

const USAGE: &str = "\
rewind
rewind list
rewind quit
rewind run --window <title or part of it> [--seconds <until it stops>] [--config <file.toml>] [--no-window]
rewind record --window <title or part of it> --out <file.mp4> [--seconds 60] [--config <file.toml>]";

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
        // For the installer, which can't replace a program that runs.
        Some("quit") => app::quit(),
        Some("run") => command_line::buffer_from_options(arguments),
        Some("record") => command_line::record_from_options(arguments, 60, false),
        None => command_line::open(arguments),
        _ => bail!("usage:\n{USAGE}"),
    }
}
