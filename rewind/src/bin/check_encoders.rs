//! Tries every encoder on this PC, in the order rewind does, with 300 blank frames of
//! 1080p. rewind uses the first one that works.

use rewind::encode::try_all;
use rewind::logging;
use rewind_core::placement::Size;
use rewind_core::settings::{Codec, Settings};

fn main() -> anyhow::Result<()> {
    let _log_guard = logging::start()?;
    for codec in [Codec::H264, Codec::Hevc] {
        let settings = Settings { codec, ..Settings::default() };
        let (adapter, trials) = try_all(&settings, Size { width: 1920, height: 1080 })?;
        println!("{codec:?} on {adapter}");
        for trial in trials {
            let result = match trial.result {
                Ok(time) => format!("works, {:.1} ms per frame", time.as_secs_f64() * 1000.0),
                Err(error) => format!("doesn't work: {error}"),
            };
            println!("  {:<11} {:?}: {result}", trial.name, trial.hand_off);
        }
    }
    Ok(())
}
