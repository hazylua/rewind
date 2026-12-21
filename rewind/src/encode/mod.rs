//! Encodes captured frames and writes them to a file.

mod audio;
mod choice;
mod mp4;
mod segment;
mod trial;
mod video;

pub use audio::{AudioEncoder, CHANNELS};
pub use choice::{EncoderKind, HandOff};
pub use mp4::Mp4Writer;
pub use segment::SegmentWriter;
pub use trial::{Trial, try_all};
pub use video::{EncodeError, FrameEncoder, TIME_BASE, VideoEncoder, VideoFormat};
