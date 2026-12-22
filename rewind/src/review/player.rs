use std::collections::VecDeque;
use std::sync::{Arc, PoisonError};
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError};
use rewind_core::placement::Size;
use rewind_core::ring::{Segment, SegmentId};
use rewind_core::time::Ticks;
use rewind_core::timeline::{self, Place, Span};

use super::frames::Frames;
use super::reader::{Decoded, PictureMaker, SegmentReader};
use super::{Command, Picture, Playback, Screen, SharedScreen};
use crate::audio::{Cue, Speaker};
use crate::buffer::{BufferView, Segments};
use crate::messages::message;

const THREADS: usize = 4;
const STEP_THREADS: usize = 6;
const HELD: Ticks = Ticks::from_seconds(30);
const HOLD_STEP: Ticks = Ticks::from_seconds(5);
const FASTEST_FULL: f64 = 2.0;
const LATEST: Ticks = Ticks::from_millis(700);
const LIVE_LAG: Ticks = Ticks::from_seconds(7);
const BUSY: Duration = Duration::from_millis(30);
const LOOK_AGAIN: Duration = Duration::from_millis(15);
const LOAD: Duration = Duration::from_millis(5);
const RETRY: Duration = Duration::from_millis(300);

pub struct Player {
    view: Arc<BufferView>,
    commands: Receiver<Command>,
    queue: VecDeque<Command>,
    screen: SharedScreen,
    changed: Box<dyn Fn() + Send>,
    decoding: Option<Decoding>,
    frames: Option<Frames>,
    pictures: PictureMaker,
    speaker: Option<Speaker>,
    visible: bool,
    room: Size,
    position: Ticks,
    wanted: Option<(Ticks, bool)>,
    asked: Option<Instant>,
    playing: Option<Playing>,
    selected: Option<Span>,
    held: Option<Held>,
    shown: Option<Shown>,
    since_previous: Option<Ticks>,
}

#[derive(Clone, Copy)]
enum Held {
    Around(Ticks),
    Selected(Span),
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Shown {
    segment: SegmentId,
    frame: usize,
    room: Size,
}

struct Decoding {
    reader: SegmentReader,
    upcoming: Option<(SegmentId, Decoded)>,
}

#[derive(Clone, Copy)]
struct Playing {
    speed: f64,
    live: bool,
    from: Ticks,
    started: Instant,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Forwards,
    Backwards,
    Keyframes,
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

    fn mode(&self) -> Mode {
        if self.speed.abs() > FASTEST_FULL {
            Mode::Keyframes
        } else if self.speed < 0.0 {
            Mode::Backwards
        } else {
            Mode::Forwards
        }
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
            queue: VecDeque::new(),
            screen,
            changed,
            decoding: None,
            frames: None,
            pictures: PictureMaker::default(),
            speaker: None,
            visible: false,
            room: Size { width: 1280, height: 720 },
            position: Ticks(0),
            wanted: None,
            asked: None,
            playing: None,
            selected: None,
            held: None,
            shown: None,
            since_previous: None,
        }
    }

    pub fn run(mut self) {
        let mut wait = Duration::MAX;
        loop {
            if self.queue.is_empty() {
                match self.commands.recv_timeout(wait) {
                    Ok(command) => self.queue.push_back(command),
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
            self.queue.extend(self.commands.try_iter());
            while let Some(command) = self.queue.pop_front() {
                self.take(command);
                if matches!(command, Command::Step { .. }) {
                    break;
                }
            }
            wait = if self.visible { self.work() } else { Duration::MAX };
            self.play_sound();
            if self.playing.is_none() && self.wanted.is_none() && self.prepare_steps(None) {
                self.close_clip();
            }
        }
    }

    fn play_sound(&mut self) {
        let playing = self.playing.filter(|playing| {
            self.visible && self.wanted.is_none() && !playing.live && playing.speed == 1.0
        });
        let cue = playing.map(|playing| Cue { from: playing.from, started: playing.started });
        if self.speaker.is_none() && cue.is_some() {
            self.speaker = Speaker::start(Arc::clone(&self.view))
                .inspect_err(|error| tracing::error!(%error, "can't play sound"))
                .ok();
        }
        if let Some(speaker) = &mut self.speaker {
            speaker.follow(cue);
        }
    }

    fn close_clip(&mut self) {
        if self.view.is_growing() {
            return;
        }
        if let Some(frames) = &mut self.frames {
            frames.close_file();
        }
        if let Some(decoding) = &mut self.decoding {
            decoding.upcoming = None;
            decoding.reader.close();
        }
    }

    fn is_interrupted(commands: &Receiver<Command>, queue: &mut VecDeque<Command>) -> bool {
        queue.extend(commands.try_iter());
        queue.iter().any(|command| !matches!(command, Command::Step { .. } | Command::Keep(_)))
    }

    fn take(&mut self, command: Command) {
        match command {
            Command::Show { time, exact } => {
                self.playing = None;
                self.asked = None;
                self.wanted = Some((time, exact));
            }
            Command::Step { forward, pressed } => self.step(forward, pressed),
            Command::Play { speed } => self.play(speed),
            Command::Pause => {
                self.playing = None;
                self.wanted = Some((self.position, true));
            }
            Command::Live => self.go_live(),
            Command::Keep(selected) => self.selected = selected,
            Command::Resize(room) => {
                self.room = room;
                if let Some(frames) = &mut self.frames {
                    frames.clear();
                }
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
                self.frames = None;
                self.shown = None;
                if self.held.take().is_some() && !self.view.hold(None) {
                    tracing::warn!("the buffer thread is busy, so it goes on holding segments");
                }
            }
        }
    }

    fn play(&mut self, speed: f64) {
        let segments = self.view.segments();
        let last = segments.last().and_then(|segment| segment.index.frames.last());
        if speed > 0.0
            && !self.view.is_growing()
            && last.is_some_and(|last| self.position >= last.at)
        {
            self.position = segments[0].index.start;
        }
        let before = self.playing;
        let playing = Playing { speed, live: false, from: self.position, started: Instant::now() };
        self.playing = Some(playing);
        if playing.mode() == Mode::Forwards {
            self.frames = None;
        }
        let continues = before.is_some_and(|before| before.mode() == Mode::Forwards);
        if !continues || playing.mode() != Mode::Forwards {
            self.wanted = Some((self.position, true));
        }
    }

    fn step(&mut self, forward: bool, pressed: Instant) {
        self.playing = None;
        let segments = self.view.segments();
        let from = match self.wanted {
            Some((time, _)) => timeline::frame_at(&segments, time),
            None => self.shown_place(&segments),
        };
        let to = from.and_then(|from| timeline::step(&segments, from, forward));
        if let Some(to) = to {
            self.wanted = Some((segments[to.segment].index.frames[to.frame].at, true));
            self.asked = Some(pressed);
        }
    }

    fn shown_place(&self, segments: &Segments) -> Option<Place> {
        let on_screen = self.shown.and_then(|shown| {
            let segment = segments.binary_search_by_key(&shown.segment, |segment| segment.id);
            segment.ok().map(|segment| Place { segment, frame: shown.frame })
        });
        on_screen.or_else(|| timeline::frame_at(segments, self.position))
    }

    fn prepare_steps(&mut self, until: Option<Instant>) -> bool {
        let segments = self.view.segments();
        let place = self.shown_place(&segments);
        let (Some(place), Some(frames)) = (place, &mut self.frames) else { return true };
        while self.queue.is_empty()
            && self.commands.is_empty()
            && until.is_none_or(|until| Instant::now() < until)
        {
            match frames.prepare(&segments, place, self.room) {
                Ok(true) => {}
                Ok(false) => return true,
                Err(error) => {
                    tracing::debug!(%error, "can't prepare the frames around the playhead");
                    frames.clear();
                    return true;
                }
            }
        }
        false
    }

    fn go_live(&mut self) {
        let newest = self.view.segments().last().map(|segment| segment.index.start);
        let from = newest.unwrap_or(self.position);
        self.playing = Some(Playing { speed: 1.0, live: true, from, started: Instant::now() });
        self.frames = None;
        self.wanted = Some((from, true));
    }

    fn work(&mut self) -> Duration {
        let segments = self.view.segments();
        let Some(recorded) = timeline::recorded(&segments) else { return RETRY };
        let (mut wait, error) = match self.advance(&segments, recorded) {
            Ok(wait) => (wait, None),
            Err(error) => {
                tracing::warn!(%error, position = ?self.position, "can't show the frame");
                self.wanted = Some((self.position, true));
                self.shown = None;
                self.frames = None;
                if let Some(decoding) = &mut self.decoding {
                    decoding.upcoming = None;
                    decoding.reader.close();
                }
                (RETRY, Some(message!("viewer.cantShow", error = error)))
            }
        };
        if !self.hold() {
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
                return Ok(Duration::ZERO);
            }
            self.wanted = None;
            self.asked = None;
            if let Some(playing) = &mut self.playing {
                playing.restart_at(time);
            }
        }
        let Some(playing) = self.playing else { return Ok(Duration::MAX) };
        if playing.live && recorded.end - self.position > LIVE_LAG {
            self.go_live();
            return Ok(Duration::ZERO);
        }
        match playing.mode() {
            Mode::Forwards => self.play_frames(segments, playing),
            Mode::Backwards | Mode::Keyframes => self.shuttle(segments, recorded, playing),
        }
    }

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
        let Some(place) = place else { return Ok(true) };
        let only_a_picture = self.playing.is_none_or(|playing| playing.mode() != Mode::Forwards);
        if exact && only_a_picture {
            return self.show_picture(segments, timeline::picture_at(segments, place));
        }
        let Some(decoding) = &mut self.decoding else { return Ok(true) };
        let segment = &segments[place.segment];
        let shown = Shown { segment: segment.id, frame: place.frame, room: self.room };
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
            if Self::is_interrupted(&self.commands, &mut self.queue) {
                return Ok(false);
            }
        }
    }

    fn show_picture(
        &mut self,
        segments: &Segments,
        place: Place,
    ) -> Result<bool, ffmpeg_next::Error> {
        let segment = segments[place.segment].id;
        let shown = Shown { segment, frame: place.frame, room: self.room };
        if self.shown == Some(shown) && self.frames.is_some() {
            return Ok(true);
        }
        let frames = match &mut self.frames {
            Some(frames) => frames,
            none => {
                let source = self.view.source().ok_or(ffmpeg_next::Error::DecoderNotFound)?;
                none.insert(Frames::new(SegmentReader::new(source, STEP_THREADS)?))
            }
        };
        let interrupted = || Self::is_interrupted(&self.commands, &mut self.queue);
        let Some(mut picture) = frames.show(segments, place, self.room, interrupted)? else {
            return Ok(false);
        };
        picture.asked = self.asked;
        self.since_previous = timeline::step(segments, place, false)
            .map(|before| picture.at - segments[before.segment].index.frames[before.frame].at);
        self.put_on_screen(shown, picture);
        Ok(true)
    }

    fn present(&mut self, segment: SegmentId, decoded: Decoded) -> Result<(), ffmpeg_next::Error> {
        let shown = Shown { segment, frame: decoded.position, room: self.room };
        let picture = self.pictures.make(decoded, self.room)?;
        self.since_previous = None;
        self.put_on_screen(shown, picture);
        Ok(())
    }

    fn put_on_screen(&mut self, shown: Shown, picture: Picture) {
        self.shown = Some(shown);
        let picture = Some(Arc::new(picture));
        self.screen.lock().unwrap_or_else(PoisonError::into_inner).picture = picture;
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
                if !self.view.is_growing() {
                    self.stop_at_end(segments);
                    break Duration::ZERO;
                }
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
        if self.playing.is_some() {
            self.position = playing.now();
            self.playing = Some(playing);
        }
        if let Some((segment, decoded)) = due
            && !(decoded.entry.repeat && self.shown.is_some())
        {
            self.present(segment, decoded)?;
        }
        Ok(wait)
    }

    fn stop_at_end(&mut self, segments: &Segments) {
        self.playing = None;
        let last = segments.last().and_then(|segment| segment.index.frames.last());
        if let Some(last) = last {
            self.position = last.at;
            self.wanted = Some((last.at, true));
        }
    }

    fn shuttle(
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
            if self.view.is_growing() {
                self.go_live();
            } else {
                self.stop_at_end(segments);
            }
            return Ok(Duration::ZERO);
        }
        if now <= recorded.start {
            self.playing = None;
            self.position = recorded.start;
            self.wanted = Some((recorded.start, true));
            return Ok(Duration::ZERO);
        }
        self.position = now;
        if playing.mode() == Mode::Keyframes {
            self.show(segments, now, false)?;
            return Ok(LOOK_AGAIN);
        }
        let began = Instant::now();
        if !self.show(segments, now, true)? {
            return Ok(Duration::ZERO);
        }
        if began.elapsed() > BUSY {
            playing.restart_at(now);
            self.playing = Some(playing);
        }
        let all_loaded = self.prepare_steps(Some(Instant::now() + LOAD));
        Ok(if all_loaded { LOAD } else { Duration::ZERO })
    }

    fn hold(&mut self) -> bool {
        let position = self.position;
        let (wanted, range) = match (self.selected, self.held) {
            (Some(selected), Some(Held::Selected(held))) if held == selected => return true,
            (Some(selected), _) => (Held::Selected(selected), (selected.start, selected.end)),
            (None, Some(Held::Around(held))) if (held - position).0.abs() < HOLD_STEP.0 => {
                return true;
            }
            (None, _) => (Held::Around(position), (position - HELD, position + HELD)),
        };
        let asked = self.view.hold(Some(range));
        if asked {
            self.held = Some(wanted);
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
        *screen = Screen {
            picture,
            position: self.position,
            playback,
            since_previous: self.since_previous,
            error,
        };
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

fn follows_gap(segments: &[Arc<Segment>], id: SegmentId, next: &Decoded) -> bool {
    let segment = segments.partition_point(|segment| segment.id < id);
    next.position == 0
        && segment > 0
        && segments
            .get(segment)
            .is_some_and(|this| segments[segment - 1].index.end < this.index.start)
}
