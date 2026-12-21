use std::env;

use anyhow::bail;
use rewind::encode::HandOff;
use rewind::{capture, command_line, logging};

const USAGE: &str = "\
rewind list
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
        Some("record") => command_line::record_from_options(arguments, 60, HandOff::CpuCopy),
        _ => bail!("usage:\n{USAGE}"),
    }
}
