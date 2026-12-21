//! The review thread: finds, decodes and times the pictures for the window.

use std::sync::{Arc, PoisonError};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError};
use rewind_core::placement::Size;
use rewind_core::ring::{Segment, SegmentId};
use rewind_core::time::Ticks;
use rewind_core::timeline::{self, Span};

use super::reader::{Decoded, PictureMaker, SegmentReader};
use super::{Command, Playback, Screen, SharedScreen};
use crate::buffer::{BufferView, Segments};

/// Enough for a second of 1080p at 144 frames in about 0.1 s.
const THREADS: usize = 4;
/// Kept from being deleted on either side of the playhead.
const HELD: Ticks = Ticks::from_seconds(30);
/// How far the playhead moves before the held range follows.
const HOLD_STEP: Ticks = Ticks::from_seconds(5);
/// Faster than this, and backwards, only keyframes are shown.
const FASTEST_FULL: f64 = 2.0;
/// Playback that falls further behind than this skips ahead.
const LATEST: Ticks = Ticks::from_millis(700);
/// A live view that falls further behind the newest frame starts over.
const LIVE_LAG: Ticks = Ticks::from_seconds(7);
/// The longest time between two looks at the clock and the commands.
const BUSY: Duration = Duration::from_millis(30);
/// How often to look for new frames at the live edge.
const LOOK_AGAIN: Duration = Duration::from_millis(15);
/// How long to wait before trying again what didn't work.
const RETRY: Duration = Duration::from_millis(300);

pub struct Player {
    view: Arc<BufferView>,
    commands: Receiver<Command>,
    screen: SharedScreen,
    changed: Box<dyn Fn() + Send>,
    /// Only there while the window is visible.
    decoding: Option<Decoding>,
    pictures: PictureMaker,
    visible: bool,
    room: Size,
    position: Ticks,
    /// The moment to show next, and whether it has to be the exact frame.
    wanted: Option<(Ticks, bool)>,
    playing: Option<Playing>,
    /// The middle of the range of segments that is held.
    held: Option<Ticks>,
    /// The frame on screen.
    shown: Option<Shown>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Shown {
    segment: SegmentId,
    frame: usize,
    room: Size,
}

struct Decoding {
    reader: SegmentReader,
    /// Decoded, but not due yet.
    upcoming: Option<(SegmentId, Decoded)>,
}

#[derive(Clone, Copy)]
struct Playing {
    speed: f64,
    live: bool,
    /// The position at the time the clock was started.
    from: Ticks,
    started: Instant,
}

impl Playing {
    fn now(&self) -> Ticks {
        let elapsed = self.started.elapsed().as_secs_f64() * self.speed;
        self.from + Ticks((elapsed * Ticks::PER_SECOND as f64) as i64)
    }

    fn restart_at(&mut self, position: Ticks) {
        self.from = position;
        self.started = Instant::now();
    }

    fn only_keyframes(&self) -> bool {
        self.speed < 0.0 || self.speed > FASTEST_FULL
    }
}

impl Player {
    pub fn new(
        view: Arc<BufferView>,
        commands: Receiver<Command>,
        screen: SharedScreen,
        changed: Box<dyn Fn() + Send>,
    ) -> Self {
        Self {
            view,
            commands,
            screen,
            changed,
            decoding: None,
            pictures: PictureMaker::default(),
            visible: false,
            room: Size { width: 1280, height: 720 },
            position: Ticks(0),
            wanted: None,
            playing: None,
            held: None,
            shown: None,
        }
    }

    pub fn run(mut self) {
        let mut wait = Duration::MAX;
        loop {
            match self.commands.recv_timeout(wait) {
                Ok(command) => self.take(command),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            // A drag sends more positions than there is time to show.
            while let Ok(command) = self.commands.try_recv() {
                self.take(command);
            }
            wait = if self.visible { self.work() } else { Duration::MAX };
        }
    }

    fn take(&mut self, command: Command) {
        match command {
            Command::Show { time, exact } => {
                self.playing = None;
                self.wanted = Some((time, exact));
            }
            Command::Play { speed } => self.play(speed),
            Command::Pause => {
                self.playing = None;
                self.wanted = Some((self.position, true));
            }
            Command::Live => self.go_live(),
            Command::Resize(room) => {
                self.room = room;
                if self.playing.is_none() && self.wanted.is_none() {
                    self.wanted = Some((self.position, true));
                }
            }
            Command::SetVisible(true) => {
                self.visible = true;
                match self.playing {
                    Some(Playing { live: true, .. }) => self.go_live(),
                    _ => self.wanted = Some((self.position, true)),
                }
            }
            Command::SetVisible(false) => {
                self.visible = false;
                self.decoding = None;
                self.shown = None;
                if self.held.take().is_some() && !self.view.hold(None) {
                    tracing::warn!("the buffer thread is busy, so it goes on holding segments");
                }
            }
        }
    }

    fn play(&mut self, speed: f64) {
        let before = self.playing;
        let playing = Playing { speed, live: false, from: self.position, started: Instant::now() };
        self.playing = Some(playing);
        // The decoder is only at the right frame if every frame was being shown.
        let continues = before.is_some_and(|before| !before.only_keyframes());
        if !continues || playing.only_keyframes() {
            self.wanted = Some((self.position, true));
        }
    }

    /// Starts with the newest segment. By the time it has been shown, the next one
    /// is there.
    fn go_live(&mut self) {
        let newest = self.view.segments().last().map(|segment| segment.index.start);
        let from = newest.unwrap_or(self.position);
        self.playing = Some(Playing { speed: 1.0, live: true, from, started: Instant::now() });
        self.wanted = Some((from, true));
    }

    /// Shows what is due and returns how long there is nothing to do.
    fn work(&mut self) -> Duration {
        let segments = self.view.segments();
        let Some(recorded) = timeline::recorded(&segments) else { return RETRY };
        let (mut wait, error) = match self.advance(&segments, recorded) {
            Ok(wait) => (wait, None),
            Err(error) => {
                // It may just have been deleted. The next try finds what is there.
                tracing::warn!(%error, position = ?self.position, "can't show the frame");
                self.wanted = Some((self.position, true));
                self.shown = None;
                if let Some(decoding) = &mut self.decoding {
                    decoding.upcoming = None;
                    decoding.reader.close();
                }
                (RETRY, Some(format!("This moment can't be shown: {error}")))
            }
        };
        if !self.hold_around_position() {
            wait = wait.min(RETRY);
        }
        self.publish(error);
        wait
    }

    fn advance(
        &mut self,
        segments: &Segments,
        recorded: Span,
    ) -> Result<Duration, ffmpeg_next::Error> {
        if self.decoding.is_none() {
            self.decoding = Some(Decoding::start(&self.view)?);
        }
        if let Some((time, exact)) = self.wanted {
            let time = Ticks(time.0.clamp(recorded.start.0, recorded.end.0));
            self.position = time;
            if !self.show(segments, time, exact)? {
                // A newer command is waiting, and it may want something else.
                return Ok(Duration::ZERO);
            }
            self.wanted = None;
            if let Some(playing) = &mut self.playing {
                playing.restart_at(time);
            }
        }
        let Some(playing) = self.playing else { return Ok(Duration::MAX) };
        if playing.live && recorded.end - self.position > LIVE_LAG {
            self.go_live();
            return Ok(Duration::ZERO);
        }
        if playing.only_keyframes() {
            self.play_keyframes(segments, recorded, playing)
        } else {
            self.play_frames(segments, playing)
        }
    }

    /// Shows one moment. Returns false if it gave up because of a newer command.
    fn show(
        &mut self,
        segments: &Segments,
        time: Ticks,
        exact: bool,
    ) -> Result<bool, ffmpeg_next::Error> {
        let place = if exact {
            timeline::frame_at(segments, time)
        } else {
            timeline::nearest_keyframe(segments, time)
        };
        let (Some(place), Some(decoding)) = (place, &mut self.decoding) else { return Ok(true) };
        let segment = &segments[place.segment];
        let shown = Shown { segment: segment.id, frame: place.frame, room: self.room };
        // Playing every frame needs the decoder to be there too.
        let only_a_picture = self.playing.is_none_or(|playing| playing.only_keyframes());
        if self.shown == Some(shown) && only_a_picture {
            return Ok(true);
        }

        decoding.upcoming = None;
        let keyframe = timeline::keyframe_before(segments, place).frame;
        let on_the_way = decoding
            .reader
            .next_position()
            .is_some_and(|(id, next)| id == segment.id && next > keyframe && next <= place.frame);
        if !on_the_way {
            decoding.reader.go_to(segment, keyframe)?;
        }
        loop {
            let decoded = decoding.reader.next()?.ok_or(ffmpeg_next::Error::InvalidData)?;
            if decoded.position == place.frame {
                self.present(segment.id, decoded)?;
                return Ok(true);
            }
            if !self.commands.is_empty() {
                return Ok(false);
            }
        }
    }

    fn present(&mut self, segment: SegmentId, decoded: Decoded) -> Result<(), ffmpeg_next::Error> {
        let shown = Shown { segment, frame: decoded.position, room: self.room };
        let picture = Arc::new(self.pictures.make(decoded, self.room)?);
        self.shown = Some(shown);
        self.screen.lock().unwrap_or_else(PoisonError::into_inner).picture = Some(picture);
        Ok(())
    }

    fn play_frames(
        &mut self,
        segments: &Segments,
        mut playing: Playing,
    ) -> Result<Duration, ffmpeg_next::Error> {
        let Some(decoding) = &mut self.decoding else { return Ok(RETRY) };
        let began = Instant::now();
        let mut due = None;
        let wait = loop {
            if decoding.upcoming.is_none() {
                decoding.upcoming = decoding.decode_next(segments)?;
            }
            let Some((segment, next)) = &decoding.upcoming else {
                // Everything recorded has been shown, and more is coming.
                playing.live = true;
                playing.speed = 1.0;
                let end = segments.last().map_or(self.position, |newest| newest.index.end);
                playing.restart_at(playing.now().min(end));
                break LOOK_AGAIN;
            };
            let now = playing.now();
            if next.entry.at > now {
                if follows_gap(segments, *segment, next) {
                    playing.restart_at(next.entry.at);
                    continue;
                }
                let left = (next.entry.at - now).as_millis_f64() / 1000.0 / playing.speed;
                break Duration::from_secs_f64(left);
            }
            if now - next.entry.at > LATEST {
                tracing::debug!(behind = ?(now - next.entry.at), "playback skips ahead");
                self.wanted = Some((now, true));
                break Duration::ZERO;
            }
            due = decoding.upcoming.take();
            if began.elapsed() > BUSY {
                break Duration::ZERO;
            }
        };
        self.position = playing.now();
        self.playing = Some(playing);
        // A repeat looks the same as what is on screen.
        if let Some((segment, decoded)) = due
            && !(decoded.entry.repeat && self.shown.is_some())
        {
            self.present(segment, decoded)?;
        }
        Ok(wait)
    }

    fn play_keyframes(
        &mut self,
        segments: &Segments,
        recorded: Span,
        mut playing: Playing,
    ) -> Result<Duration, ffmpeg_next::Error> {
        if let Some(gap) =
            timeline::gaps(segments).find(|gap| (gap.start..gap.end).contains(&playing.now()))
        {
            playing.restart_at(if playing.speed > 0.0 { gap.end } else { gap.start - Ticks(1) });
        }
        let now = playing.now();
        self.playing = Some(playing);
        if now >= recorded.end {
            self.go_live();
            return Ok(Duration::ZERO);
        }
        if now <= recorded.start {
            self.playing = None;
            self.wanted = Some((recorded.start, true));
            return Ok(Duration::ZERO);
        }
        self.position = now;
        self.show(segments, now, false)?;
        Ok(LOOK_AGAIN)
    }

    /// Asks to keep what is around the playhead. Returns false if that has to be
    /// tried again.
    fn hold_around_position(&mut self) -> bool {
        let position = self.position;
        if self.held.is_some_and(|held| (held - position).0.abs() < HOLD_STEP.0) {
            return true;
        }
        let asked = self.view.hold(Some((position - HELD, position + HELD)));
        if asked {
            self.held = Some(position);
        }
        asked
    }

    fn publish(&self, error: Option<String>) {
        let playback = match self.playing {
            None => Playback::Paused,
            Some(playing) if playing.live => Playback::Live,
            Some(playing) => Playback::Playing(playing.speed),
        };
        let mut screen = self.screen.lock().unwrap_or_else(PoisonError::into_inner);
        let picture = screen.picture.take();
        *screen = Screen { picture, position: self.position, playback, error };
        drop(screen);
        (self.changed)();
    }
}

impl Decoding {
    fn start(view: &BufferView) -> Result<Self, ffmpeg_next::Error> {
        let source = view.source().ok_or(ffmpeg_next::Error::DecoderNotFound)?;
        let reader = SegmentReader::new(source, THREADS)?;
        Ok(Self { reader, upcoming: None })
    }

    /// The frame after the last one, also from the next segment.
    fn decode_next(
        &mut self,
        segments: &Segments,
    ) -> Result<Option<(SegmentId, Decoded)>, ffmpeg_next::Error> {
        loop {
            let Some((id, _)) = self.reader.next_position() else { return Ok(None) };
            if let Some(decoded) = self.reader.next()? {
                return Ok(Some((id, decoded)));
            }
            let next = segments.partition_point(|segment| segment.id <= id);
            let Some(next) = segments.get(next) else { return Ok(None) };
            self.reader.go_to(next, 0)?;
        }
    }
}

/// Whether nothing was recorded right before `next`.
fn follows_gap(segments: &[Arc<Segment>], id: SegmentId, next: &Decoded) -> bool {
    let segment = segments.partition_point(|segment| segment.id < id);
    next.position == 0
        && segment > 0
        && segments
            .get(segment)
            .is_some_and(|this| segments[segment - 1].index.end < this.index.start)
}
