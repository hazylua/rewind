//! Sends captured frames to the hardware encoder as D3D11 textures for 10 s,
//! without a CPU copy. It takes the same options as `rewind record`, and fails
//! rather than fall back when the shared device doesn't work.

use std::env;

use rewind::encode::HandOff;
use rewind::{command_line, logging};

fn main() -> anyhow::Result<()> {
    let _log_guard = logging::start()?;
    command_line::record_from_options(env::args().skip(1), 10, HandOff::ZeroCopy)
}
