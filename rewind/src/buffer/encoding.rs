use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use ffmpeg_next::Packet;
use rewind_core::cutter::{Cutter, EncodedFrame};
use rewind_core::index::SegmentIndex;
use rewind_core::ring::{Segment, SegmentId};
use rewind_core::settings::Settings;
use rewind_core::time::Ticks;
use rewind_core::timing::FrameTimer;
use windows_capture::window::Window;

use super::clip::StreamFormats;
use super::folder::BufferFolder;
use super::keeper::Message;
use super::view::EncoderInUse;
use crate::audio::Block;
use crate::capture::{self, CapturedFrame, FrameReceiver, Received};
use crate::encode::{AudioEncoder, EncodeError, SegmentWriter, VideoEncoder, VideoFormat};
use crate::ffi::d3d::{self, Comparer, Gpu};
use crate::messages::message;

const QUIET: Ticks = Ticks::from_millis(50);
const QUIET_WAIT: Duration = Duration::from_millis(50);

const SOUND_WAIT: Ticks = Ticks::from_millis(200);
const SOUND_CHECK: Duration = Duration::from_millis(5);

const BETWEEN_RUNS: Ticks = Ticks::from_seconds(1);

const SLOW: Duration = Duration::from_millis(20);

const TIME_TOLERANCE: i64 = Ticks::PER_SECOND / 10_000;

#[derive(Debug, thiserror::Error)]
pub enum BufferError {
    #[error(transparent)]
    Encode(#[from] EncodeError),
    #[error("{}", message!("buffer.cantWriteSegment", error = .0))]
    Write(#[from] ffmpeg_next::Error),
    #[error(transparent)]
    Capture(#[from] capture::Error),
    #[error(transparent)]
    Direct3D(#[from] d3d::Error),
    #[error("{}", message!("encoder.lostFrame"))]
    Order,
    #[error("{}", message!("buffer.threadStopped"))]
    KeeperStopped,
}

pub struct Source {
    pub window: Window,
    pub frames: FrameReceiver,
    pub sound: Option<Receiver<Block>>,
}

#[derive(Debug, Default)]
pub struct EncodeCounters {
    pub pictures: AtomicU64,
    pub repeats: AtomicU64,
}

pub struct Links {
    pub folder: Arc<BufferFolder>,
    pub messages: Sender<Message>,
    pub cut_requested: Arc<AtomicBool>,
    pub counters: Arc<EncodeCounters>,
}

pub struct SegmentEncoder {
    settings: Settings,
    links: Links,

    video: VideoEncoder,
    audio: AudioEncoder,
    sound: Option<Receiver<Block>>,
    timer: FrameTimer,
    comparer: Comparer,
    last: Option<CapturedFrame>,
    last_keyframe: Ticks,
    encoding: VecDeque<Sent>,
    recording: bool,

    cutter: Cutter,
    writer: Option<SegmentWriter>,
    closing: Option<Closing>,
    segment: SegmentId,
}

struct Closing {
    writer: SegmentWriter,
    index: SegmentIndex,
    segment: SegmentId,
    cut: bool,
}

struct Sent {
    at: Ticks,
    repeat: bool,
    cut: bool,
}

fn timed<T>(step: &'static str, run: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let result = run();
    let took = start.elapsed();
    if took > SLOW {
        tracing::warn!(step, ?took, "recording was held up");
    }
    result
}

impl SegmentEncoder {
    pub fn new(
        gpu: &Gpu,
        format: VideoFormat,
        settings: &Settings,
        links: Links,
    ) -> Result<Self, BufferError> {
        Ok(Self {
            settings: settings.clone(),
            links,
            video: VideoEncoder::open(gpu, format, settings, false)?,
            audio: AudioEncoder::new()?,
            sound: None,
            timer: FrameTimer::new(settings.keyframe_interval()),
            comparer: Comparer::new(gpu)?,
            last: None,
            last_keyframe: Ticks(0),
            encoding: VecDeque::new(),
            recording: false,
            cutter: Cutter::default(),
            writer: None,
            closing: None,
            segment: 0,
        })
    }

    pub fn continue_after(&mut self, last: &Segment) {
        self.segment = last.id + 1;
        self.timer.start_at(last.index.end + BETWEEN_RUNS);
        self.cutter = Cutter::after(last.index.frames.last().map_or(0, |frame| frame.number + 1));
    }

    pub fn encoder(&self) -> EncoderInUse {
        let name = self.video.kind.ffmpeg_name(self.settings.codec);
        EncoderInUse { kind: self.video.kind, hand_off: self.video.hand_off, name }
    }

    pub fn stream_formats(&self) -> StreamFormats {
        StreamFormats { video: self.video.parameters(), audio: self.audio.parameters() }
    }

    pub fn run(mut self, sources: &Receiver<Source>) -> Result<(), BufferError> {
        loop {
            match sources.recv_timeout(QUIET_WAIT) {
                Ok(mut source) => {
                    self.sound = source.sound.take();
                    self.encode_source(&source)?;
                }
                Err(RecvTimeoutError::Timeout) => self.answer_cut_without_frames()?,
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            }
        }
    }

    fn encode_source(&mut self, source: &Source) -> Result<(), BufferError> {
        loop {
            match source.frames.wait(QUIET_WAIT) {
                Received::Frame(frame) => self.encode_captured(frame, &source.frames)?,
                Received::Nothing if capture::is_showing(source.window) => self.fill_quiet()?,
                Received::Nothing => {
                    if self.recording {
                        tracing::info!("recording paused: the window is minimised or closed");
                    }
                    self.pause()?;
                }
                Received::Ended => break,
            }
            self.close_with_sound()?;
        }
        self.last = None;
        self.pause()
    }

    fn encode_captured(
        &mut self,
        frame: CapturedFrame,
        frames: &FrameReceiver,
    ) -> Result<(), BufferError> {
        let repeat = match &self.last {
            Some(last) => timed("compare", || self.comparer.same(&last.texture, &frame.texture))?,
            None => false,
        };
        self.encode(&frame, frame.captured_at, repeat)?;
        if repeat {
            frames.recycle(frame);
        } else if let Some(previous) = self.last.replace(frame) {
            frames.recycle(previous);
        }
        Ok(())
    }

    fn encode(
        &mut self,
        frame: &CapturedFrame,
        at: Ticks,
        repeat: bool,
    ) -> Result<(), BufferError> {
        let cut = self.links.cut_requested.swap(false, Ordering::Relaxed);
        if cut || !self.recording {
            self.timer.force_keyframe();
        }
        let timing = self.timer.next(at);
        if !self.recording {
            self.recording = true;
            self.audio.skip_to(timing.pts);
        }
        if timing.adjusted {
            tracing::warn!(captured_at = at.0, "two frames share a capture time");
        }
        if timing.keyframe {
            self.last_keyframe = at;
        }
        timed("encode", || self.video.send(&frame.texture, timing))?;
        self.encoding.push_back(Sent { at: timing.pts, repeat, cut });
        let counters = &self.links.counters;
        let counter = if repeat { &counters.repeats } else { &counters.pictures };
        counter.fetch_add(1, Ordering::Relaxed);
        self.write_ready_packets()
    }

    fn fill_quiet(&mut self) -> Result<(), BufferError> {
        let Some(last) = self.last.take() else { return self.answer_cut_without_frames() };
        let at = capture::now()? - QUIET;
        let due = at - self.last_keyframe >= self.settings.keyframe_interval();
        let result = if due || self.links.cut_requested.load(Ordering::Relaxed) {
            self.encode(&last, at, true)
        } else {
            Ok(())
        };
        self.last = Some(last);
        result
    }

    fn pause(&mut self) -> Result<(), BufferError> {
        if self.recording {
            self.recording = false;
            self.video.finish()?;
            self.write_ready_packets()?;
            if !self.encoding.is_empty() {
                return Err(BufferError::Order);
            }
            if let Some(index) = self.cutter.finish() {
                self.close_segment(index)?;
            }
            while self.closing.is_some() {
                self.close_with_sound()?;
                thread::sleep(SOUND_CHECK);
            }
            self.video.reopen()?;
        }
        self.answer_cut_without_frames()
    }

    fn answer_cut_without_frames(&self) -> Result<(), BufferError> {
        if self.links.cut_requested.swap(false, Ordering::Relaxed) {
            self.send(Message::UpToDate)?;
        }
        Ok(())
    }

    fn write_ready_packets(&mut self) -> Result<(), BufferError> {
        while let Some(packet) = self.video.receive()? {
            let sent = self.encoding.pop_front().ok_or(BufferError::Order)?;
            let time = packet.pts().ok_or(BufferError::Order)?;
            if (time - sent.at.0).abs() > TIME_TOLERANCE {
                return Err(BufferError::Order);
            }
            self.write(packet, &sent)?;
        }
        Ok(())
    }

    fn write(&mut self, mut packet: Packet, sent: &Sent) -> Result<(), BufferError> {
        let frame = EncodedFrame {
            at: sent.at,
            keyframe: packet.is_key(),
            repeat: sent.repeat,
            cut: sent.cut,
        };
        if let Some(index) = self.cutter.push(frame) {
            self.close_segment(index)?;
        }
        if sent.cut {
            match &mut self.closing {
                Some(closing) => closing.cut = true,
                None => self.send(Message::UpToDate)?,
            }
        }
        if self.writer.is_none() {
            let path = self.links.folder.unfinished(self.segment);
            let (video, audio) = (self.video.context(), self.audio.context());
            let writer = timed("create a file", || SegmentWriter::create(&path, video, audio))?;
            self.writer = Some(writer);
        }
        self.close_with_sound()?;
        if let Some(writer) = &mut self.writer {
            if self.closing.is_none() {
                for (first_sample, packet) in self.audio.take_before(sent.at) {
                    writer.write_audio(first_sample, packet)?;
                }
            }
            packet.set_pts(Some(sent.at.0));
            packet.set_dts(Some(sent.at.0));
            timed("write", || writer.write_video(packet))?;
        }
        Ok(())
    }

    fn close_segment(&mut self, index: SegmentIndex) -> Result<(), BufferError> {
        while self.closing.is_some() {
            self.close_with_sound()?;
            thread::sleep(SOUND_CHECK);
        }
        if let Some(writer) = self.writer.take() {
            let segment = self.segment;
            self.closing = Some(Closing { writer, index, segment, cut: false });
            self.segment += 1;
        }
        self.close_with_sound()
    }

    fn close_with_sound(&mut self) -> Result<(), BufferError> {
        self.take_sound()?;
        let Some(closing) = &mut self.closing else { return Ok(()) };
        for (first_sample, packet) in self.audio.take_before(closing.index.end) {
            closing.writer.write_audio(first_sample, packet)?;
        }
        if !self.audio.is_complete_to(closing.index.end) {
            return Ok(());
        }
        if let Some(Closing { writer, mut index, segment, cut }) = self.closing.take() {
            index.audio = timed("close a file", || writer.finish())?;
            self.send(Message::Closed(segment, index))?;
            if cut {
                self.send(Message::UpToDate)?;
            }
        }
        Ok(())
    }

    fn take_sound(&mut self) -> Result<(), BufferError> {
        let origin = self.timer.origin().filter(|_| self.recording || self.closing.is_some());
        let Some(origin) = origin else {
            self.sound.iter().flat_map(Receiver::try_iter).for_each(drop);
            return Ok(());
        };
        for block in self.sound.iter().flat_map(Receiver::try_iter) {
            self.audio.push(block.at - origin, &block.samples)?;
        }
        let wait = if self.sound.is_some() { SOUND_WAIT } else { Ticks(0) };
        self.audio.fill_to(capture::now()? - origin - wait)?;
        Ok(())
    }

    fn send(&self, message: Message) -> Result<(), BufferError> {
        timed("hand over", || self.links.messages.send(message))
            .map_err(|_| BufferError::KeeperStopped)
    }
}
