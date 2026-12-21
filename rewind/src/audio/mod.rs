mod loopback;
mod reader;
mod speaker;

pub use loopback::{Block, Heard, Loopback};
pub use speaker::{Cue, Speaker};

use rewind_core::audio_map::SAMPLE_RATE;
use wasapi::{SampleType, WaveFormat};

use crate::encode::CHANNELS;

const SAMPLE_BYTES: usize = size_of::<f32>();

fn wave_format() -> WaveFormat {
    WaveFormat::new(32, 32, SampleType::Float, SAMPLE_RATE as usize, CHANNELS, None)
}
