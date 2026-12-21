use std::collections::VecDeque;
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

use ffmpeg_next::Error;
use rewind_core::ring::Segment;
use rewind_core::settings::Settings;
use rewind_core::time::Ticks;

use super::{Clip, ClipError, ClipWriter, VIDEO};
use crate::buffer::Source;
use crate::encode::{EncoderKind, FrameEncoder, TIME_BASE, VideoFormat};
use crate::ffi::ffmpeg::{Scaler, describe};
use crate::review::reader::SegmentReader;

#[derive(Clone)]
pub struct Encoding {
    pub kind: EncoderKind,
    pub format: VideoFormat,
    pub settings: Settings,
}

pub struct Lead {
    pub segment: Arc<Segment>,
    pub keyframe: usize,
    pub frames: Range<usize>,
    pub source: Source,
    pub encoding: Encoding,
}

const THREADS: usize = 2;

pub fn write(
    clip: &Clip,
    lead: &Lead,
    path: &Path,
    progress: &dyn Fn(f32),
) -> Result<ClipWriter, ClipError> {
    let Encoding { kind, format, settings } = &lead.encoding;
    let encoder = FrameEncoder::open(*kind, *format, settings)?;
    let parameters = encoder.parameters();
    let can_join = describe(&parameters) == describe(&clip.formats.video);
    let video = if can_join { &clip.formats.video } else { &parameters };
    let copied: usize = clip.parts.iter().map(|part| part.frames.len()).sum();
    let total = lead.frames.len() + if can_join { 0 } else { copied };
    tracing::info!(frames = total, copied, can_join, "encoding frames of the clip again");

    let mut writer = ClipWriter::create(path, clip, video)?;
    let mut transcoder = Transcoder {
        reader: SegmentReader::new(lead.source.clone(), THREADS)?,
        encoder,
        scaler: None,
        waiting: VecDeque::new(),
        end: clip.end,
        done: 0,
        total,
        progress,
    };
    transcoder.encode(&mut writer, &lead.segment, lead.keyframe, lead.frames.clone())?;
    if can_join {
        transcoder.finish(&mut writer)?;
        for part in &clip.parts {
            writer.copy(part, true)?;
        }
        return Ok(writer);
    }
    for part in &clip.parts {
        let segment = Segment { id: part.id, index: part.index.clone(), bytes: 0 };
        transcoder.encode(
            &mut writer,
            &Arc::new(segment),
            part.frames.start,
            part.frames.clone(),
        )?;
        writer.copy(part, false)?;
    }
    transcoder.finish(&mut writer)?;
    Ok(writer)
}

struct Transcoder<'a> {
    reader: SegmentReader,
    encoder: FrameEncoder,
    scaler: Option<Scaler>,
    waiting: VecDeque<(Ticks, Ticks)>,
    end: Ticks,
    done: usize,
    total: usize,
    progress: &'a dyn Fn(f32),
}

impl Transcoder<'_> {
    fn encode(
        &mut self,
        writer: &mut ClipWriter,
        segment: &Arc<Segment>,
        keyframe: usize,
        frames: Range<usize>,
    ) -> Result<(), ClipError> {
        if frames.is_empty() {
            return Ok(());
        }
        self.reader.go_to(segment, keyframe)?;
        loop {
            let decoded = self.reader.next()?.ok_or(Error::InvalidData)?;
            if decoded.position < frames.start {
                continue;
            }
            let picture = decoded.picture();
            let scaler = match &mut self.scaler {
                Some(scaler) => scaler,
                none => none.insert(Scaler::to_nv12(picture)?),
            };
            let mut frame = scaler.run(picture)?;
            let at = decoded.entry.at - writer.start;
            let next = segment.index.frames.get(decoded.position + 1);
            let next = next.map_or(segment.index.end, |next| next.at).min(self.end);
            frame.set_pts(Some(at.0));
            let keyframe = decoded.entry.keyframe || self.done == 0;
            self.encoder.send(frame, keyframe)?;
            self.waiting.push_back((at, next - decoded.entry.at));
            self.write_ready(writer)?;
            self.done += 1;
            (self.progress)(self.done as f32 / self.total as f32);
            if decoded.position + 1 >= frames.end {
                return Ok(());
            }
        }
    }

    fn finish(&mut self, writer: &mut ClipWriter) -> Result<(), ClipError> {
        self.encoder.finish()?;
        self.write_ready(writer)?;
        if self.waiting.is_empty() { Ok(()) } else { Err(ClipError::Order) }
    }

    fn write_ready(&mut self, writer: &mut ClipWriter) -> Result<(), ClipError> {
        while let Some(mut packet) = self.encoder.receive()? {
            let (at, duration) = self.waiting.pop_front().ok_or(ClipError::Order)?;
            if packet.pts().is_none_or(|pts| (pts - at.0).abs() > Ticks::from_millis(1).0) {
                return Err(ClipError::Order);
            }
            writer.write(&mut packet, VIDEO, at.0, duration.0, TIME_BASE)?;
        }
        Ok(())
    }
}
