use std::sync::Arc;

use ffmpeg_next::{Packet, codec, decoder, format, frame, media};
use rewind_core::index::FrameEntry;
use rewind_core::placement::Size;
use rewind_core::ring::{Segment, SegmentId};

use super::frames::Small;
use super::{Picture, fitted};
use crate::buffer::{Files, Source};
use crate::ffi::ffmpeg::{Scaler, open_known, pixels, seek_to_keyframe};

pub struct SegmentReader {
    source: Source,
    decoder: decoder::Video,
    open: Option<Open>,
}

struct Open {
    segment: Arc<Segment>,
    input: format::context::Input,
    read: usize,
    next: usize,
    at_end: bool,
}

pub struct Decoded {
    pub entry: FrameEntry,
    pub position: usize,
    frame: frame::Video,
}

impl Decoded {
    pub fn picture(&self) -> &frame::Video {
        &self.frame
    }
}

impl SegmentReader {
    pub fn new(source: Source, threads: usize) -> Result<Self, ffmpeg_next::Error> {
        let mut context = codec::Context::from_parameters(source.formats.video.clone())?;
        let mut threading = codec::threading::Config::kind(codec::threading::Type::Frame);
        threading.count = threads;
        context.set_threading(threading);
        Ok(Self { source, decoder: context.decoder().video()?, open: None })
    }

    pub fn next_position(&self) -> Option<(SegmentId, usize)> {
        self.open.as_ref().map(|open| (open.segment.id, open.next))
    }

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
            None => self.open_at(segment, keyframe)?,
        };
        while open.read < keyframe {
            open.next_packet()?.ok_or(ffmpeg_next::Error::InvalidData)?;
        }
        open.next = keyframe;
        self.open = Some(open);
        Ok(())
    }

    fn open_at(&self, segment: &Arc<Segment>, keyframe: usize) -> Result<Open, ffmpeg_next::Error> {
        let (input, read) = match &self.source.files {
            Files::Buffer(folder) => (open_known(&folder.segment(segment.id))?, 0),
            Files::Clip(file) => {
                let mut input = open_known(&file.path)?;
                let video = input.streams().best(media::Type::Video);
                let video = video.ok_or(ffmpeg_next::Error::StreamNotFound)?.index();
                let entry = segment.index.frames.get(keyframe);
                let at = entry.ok_or(ffmpeg_next::Error::InvalidData)?.at;
                seek_to_keyframe(&mut input, video, file.time(at))?;
                (input, keyframe)
            }
        };
        Ok(Open { segment: Arc::clone(segment), input, read, next: read, at_end: false })
    }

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

    pub fn close(&mut self) {
        self.open = None;
    }
}

impl Open {
    fn next_packet(&mut self) -> Result<Option<Packet>, ffmpeg_next::Error> {
        if self.read >= self.segment.index.frames.len() {
            return Ok(None);
        }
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

const SCALE_THREADS: u32 = 4;

#[derive(Default)]
pub struct PictureMaker {
    direct: Option<Scaler>,
    shrinking: Option<Scaler>,
    coloring: Option<Scaler>,
}

impl PictureMaker {
    pub fn make(&mut self, decoded: Decoded, room: Size) -> Result<Picture, ffmpeg_next::Error> {
        let Decoded { entry, frame, .. } = decoded;
        let size = fitted(size_of(&frame), room);
        let to_rgba = |from: &_, to| Scaler::to_rgba(from, to, SCALE_THREADS);
        let rgba = fitting(&mut self.direct, &frame, size, to_rgba)?.run(&frame)?;
        let rgba = pixels(&rgba);
        Ok(Picture { size, rgba, at: entry.at, number: entry.number, asked: None })
    }

    pub fn shrink(&mut self, decoded: Decoded, room: Size) -> Result<Small, ffmpeg_next::Error> {
        let Decoded { entry, frame, .. } = decoded;
        let size = fitted(size_of(&frame), room);
        let to_planes = |from: &_, to| Scaler::to_planes(from, to, SCALE_THREADS);
        let small = fitting(&mut self.shrinking, &frame, size, to_planes)?.run(&frame)?;
        Ok(Small { frame: small, at: entry.at, number: entry.number })
    }

    pub fn color(&mut self, small: &Small) -> Result<Picture, ffmpeg_next::Error> {
        let Small { frame, at, number } = small;
        let size = size_of(frame);
        let to_rgba = |from: &_, to| Scaler::to_rgba(from, to, 1);
        let rgba = fitting(&mut self.coloring, frame, size, to_rgba)?.run(frame)?;
        let rgba = pixels(&rgba);
        Ok(Picture { size, rgba, at: *at, number: *number, asked: None })
    }
}

fn size_of(frame: &frame::Video) -> Size {
    Size { width: frame.width(), height: frame.height() }
}

fn fitting<'a>(
    scaler: &'a mut Option<Scaler>,
    from: &frame::Video,
    to: Size,
    make: fn(&frame::Video, Size) -> Result<Scaler, ffmpeg_next::Error>,
) -> Result<&'a mut Scaler, ffmpeg_next::Error> {
    let last = scaler.take().filter(|scaler| scaler.fits(from, to));
    let fitting = last.map_or_else(|| make(from, to), Ok)?;
    Ok(scaler.insert(fitting))
}
