//! Encodes captured frames and writes them to a file.

mod audio;
mod choice;
mod mp4;
mod segment;
mod video;

pub use audio::{AudioEncoder, CHANNELS};
pub use choice::{EncoderKind, HandOff};
pub use mp4::Mp4Writer;
pub use segment::SegmentWriter;
pub use video::{EncodeError, TIME_BASE, VideoEncoder, VideoFormat};
