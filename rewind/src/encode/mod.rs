//! Encodes captured frames and writes them to a file.

mod choice;
mod mp4;
mod video;

pub use choice::{EncoderKind, HandOff};
pub use mp4::Mp4Writer;
pub use video::{EncodeError, VideoEncoder, VideoFormat};
