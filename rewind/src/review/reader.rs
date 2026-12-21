//! Decodes the frames of segments, one after the other.

use std::sync::Arc;

use ffmpeg_next::{Packet, codec, decoder, format, frame, media};
use rewind_core::index::FrameEntry;
use rewind_core::placement::Size;
use rewind_core::ring::{Segment, SegmentId};

use super::{Picture, fitted};
use crate::buffer::Source;
use crate::ffi::ffmpeg::{Scaler, open_known};

pub struct SegmentReader {
    source: Source,
    decoder: decoder::Video,
    open: Option<Open>,
}

struct Open {
    segment: Arc<Segment>,
    input: format::context::Input,
    /// Video packets read so far. The decoder works on several at a time.
    read: usize,
    /// The position of the frame that comes out next.
    next: usize,
    /// The file has no more packets, and the decoder has been told.
    at_end: bool,
}

/// A frame and its entry in the index.
pub struct Decoded {
    pub entry: FrameEntry,
    /// Its position in the segment's list of frames.
    pub position: usize,
    frame: frame::Video,
}

impl SegmentReader {
    /// Decodes on the CPU. Beside a game the GPU decodes as quickly, but each picture
    /// then waits for the game's graphics work before it can be copied.
    pub fn new(source: Source, threads: usize) -> Result<Self, ffmpeg_next::Error> {
        let mut context = codec::Context::from_parameters(source.formats.video.clone())?;
        let mut threading = codec::threading::Config::kind(codec::threading::Type::Frame);
        threading.count = threads;
        context.set_threading(threading);
        Ok(Self { source, decoder: context.decoder().video()?, open: None })
    }

    /// Where the next frame comes from: the segment and the position in it.
    pub fn next_position(&self) -> Option<(SegmentId, usize)> {
        self.open.as_ref().map(|open| (open.segment.id, open.next))
    }

    /// Continues at a keyframe. Everything decoded before is forgotten.
    pub fn go_to(
        &mut self,
        segment: &Arc<Segment>,
        keyframe: usize,
    ) -> Result<(), ffmpeg_next::Error> {
        self.decoder.flush();
        let reusable = self
            .open
            .take()
            .filter(|open| open.segment.id == segment.id && open.read <= keyframe && !open.at_end);
        let mut open = match reusable {
            Some(open) => open,
            None => Open {
                segment: Arc::clone(segment),
                input: open_known(&self.source.folder.segment(segment.id))?,
                read: 0,
                next: 0,
                at_end: false,
            },
        };
        while open.read < keyframe {
            open.next_packet()?.ok_or(ffmpeg_next::Error::InvalidData)?;
        }
        open.next = keyframe;
        self.open = Some(open);
        Ok(())
    }

    /// The next frame of the segment, or `None` after its last one.
    pub fn next(&mut self) -> Result<Option<Decoded>, ffmpeg_next::Error> {
        let Some(open) = &mut self.open else { return Ok(None) };
        let mut frame = frame::Video::empty();
        loop {
            match self.decoder.receive_frame(&mut frame) {
                Ok(()) => {
                    let position = frame.pts().and_then(|pts| usize::try_from(pts).ok());
                    let position = position.ok_or(ffmpeg_next::Error::InvalidData)?;
                    let entry = open.segment.index.frames.get(position).copied();
                    let entry = entry.ok_or(ffmpeg_next::Error::InvalidData)?;
                    open.next = position + 1;
                    return Ok(Some(Decoded { entry, position, frame }));
                }
                Err(ffmpeg_next::Error::Eof) => return Ok(None),
                Err(ffmpeg_next::Error::Other { errno: ffmpeg_next::error::EAGAIN }) => {}
                Err(error) => return Err(error),
            }
            match open.next_packet()? {
                Some(packet) => self.decoder.send_packet(&packet)?,
                None => {
                    open.at_end = true;
                    self.decoder.send_eof()?;
                }
            }
        }
    }

    /// Lets go of the file.
    pub fn close(&mut self) {
        self.open = None;
    }
}

impl Open {
    /// The next video packet, with its position as its time. The decoder passes that
    /// on unchanged, while the times in the file are rounded.
    fn next_packet(&mut self) -> Result<Option<Packet>, ffmpeg_next::Error> {
        let mut packet = Packet::empty();
        loop {
            match packet.read(&mut self.input) {
                Ok(()) => {}
                Err(ffmpeg_next::Error::Eof) => return Ok(None),
                Err(error) => return Err(error),
            }
            let stream = self.input.stream(packet.stream());
            if stream.is_some_and(|stream| stream.parameters().medium() == media::Type::Video) {
                packet.set_pts(Some(self.read as i64));
                packet.set_dts(Some(self.read as i64));
                self.read += 1;
                return Ok(Some(packet));
            }
        }
    }
}

/// Turns decoded frames into pictures.
#[derive(Default)]
pub struct PictureMaker {
    scaler: Option<Scaler>,
}

impl PictureMaker {
    pub fn make(&mut self, decoded: Decoded, room: Size) -> Result<Picture, ffmpeg_next::Error> {
        let frame = decoded.frame;
        let size = fitted(Size { width: frame.width(), height: frame.height() }, room);
        let mut scaler = match self.scaler.take() {
            Some(scaler) if scaler.fits(&frame, size) => scaler,
            _ => Scaler::new(&frame, size)?,
        };
        let rgba = scaler.run(&frame)?;
        self.scaler = Some(scaler);
        Ok(Picture { size, rgba, at: decoded.entry.at, number: decoded.entry.number })
    }
}
