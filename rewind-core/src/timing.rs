use crate::settings::FrameRateCap;
use crate::time::Ticks;

/// What the encoder should do with a captured frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameTiming {
    /// Time since the first frame of the recording, or of the buffer it continues.
    pub pts: Ticks,
    pub keyframe: bool,
    /// The capture time was not later than the previous frame's, so `pts` was
    /// moved to one tick after it. Encoders reject repeated timestamps, and
    /// dropping the frame would lose it.
    pub adjusted: bool,
}

/// Turns capture times into stream times and decides where keyframes go.
/// Keyframes follow elapsed time, because the frame rate is variable and a
/// frame count would give groups of unpredictable length.
#[derive(Clone, Debug)]
pub struct FrameTimer {
    keyframe_interval: Ticks,
    keyframe_forced: bool,
    /// The time of the first frame.
    start: Ticks,
    previous: Option<Previous>,
}

#[derive(Clone, Copy, Debug)]
struct Previous {
    origin: Ticks,
    pts: Ticks,
    keyframe_pts: Ticks,
}

impl FrameTimer {
    pub fn new(keyframe_interval: Ticks) -> Self {
        Self { keyframe_interval, keyframe_forced: false, start: Ticks(0), previous: None }
    }

    /// Gives the first frame this time instead of zero, to go on after what was
    /// recorded earlier.
    pub fn start_at(&mut self, start: Ticks) {
        self.start = start;
    }

    /// Asks for a keyframe on the next frame, however soon it comes.
    pub fn force_keyframe(&mut self) {
        self.keyframe_forced = true;
    }

    /// The capture time that stream times count from.
    pub fn origin(&self) -> Option<Ticks> {
        self.previous.map(|previous| previous.origin)
    }

    pub fn next(&mut self, captured_at: Ticks) -> FrameTiming {
        let forced = std::mem::take(&mut self.keyframe_forced);
        let Some(previous) = self.previous else {
            let (pts, origin) = (self.start, captured_at - self.start);
            self.previous = Some(Previous { origin, pts, keyframe_pts: pts });
            return FrameTiming { pts, keyframe: true, adjusted: false };
        };

        let elapsed = captured_at - previous.origin;
        let adjusted = elapsed <= previous.pts;
        let pts = if adjusted { previous.pts + Ticks(1) } else { elapsed };
        let keyframe = forced || pts - previous.keyframe_pts >= self.keyframe_interval;
        let keyframe_pts = if keyframe { pts } else { previous.keyframe_pts };
        self.previous = Some(Previous { origin: previous.origin, pts, keyframe_pts });
        FrameTiming { pts, keyframe, adjusted }
    }
}

/// Decides which frames a frame-rate cap keeps.
#[derive(Clone, Debug)]
pub struct FrameRateLimiter {
    interval: Option<Ticks>,
    next_due: Option<Ticks>,
}

impl FrameRateLimiter {
    pub fn new(cap: FrameRateCap) -> Self {
        let interval =
            cap.frames_per_second().map(|rate| Ticks(Ticks::PER_SECOND / i64::from(rate)));
        Self { interval, next_due: None }
    }

    /// Returns whether to keep the frame captured at `captured_at`.
    pub fn keep(&mut self, captured_at: Ticks) -> bool {
        let Some(interval) = self.interval else { return true };
        let Some(due) = self.next_due else {
            self.next_due = Some(captured_at + interval);
            return true;
        };

        // Refreshes jitter by a fraction of a millisecond. Without the margin a
        // 60 Hz source capped at 60 would lose every frame that is slightly early.
        let margin = Ticks(interval.0 / 8);
        if captured_at + margin < due {
            return false;
        }
        // Stay on the grid while frames keep up, start a new one after a pause.
        let on_grid = due + interval;
        self.next_due = Some(if on_grid > captured_at { on_grid } else { captured_at + interval });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn millis(value: i64) -> Ticks {
        Ticks::from_millis(value)
    }

    #[test]
    fn goes_on_after_what_was_recorded_earlier() {
        let mut timer = FrameTimer::new(Ticks::from_seconds(1));
        timer.start_at(Ticks::from_seconds(30));
        let first = timer.next(Ticks::from_seconds(500));
        assert_eq!((first.pts, first.keyframe), (Ticks::from_seconds(30), true));
        assert_eq!(timer.origin(), Some(Ticks::from_seconds(470)));
        let second = timer.next(Ticks::from_millis(500_007));
        assert_eq!((second.pts, second.keyframe), (Ticks::from_millis(30_007), false));
    }

    #[test]
    fn first_frame_is_a_keyframe_at_zero() {
        let mut timer = FrameTimer::new(millis(1000));
        let timing = timer.next(millis(987_654));
        assert_eq!(timing, FrameTiming { pts: Ticks(0), keyframe: true, adjusted: false });
    }

    #[test]
    fn keeps_irregular_gaps_exactly() {
        let mut timer = FrameTimer::new(millis(1000));
        let start = Ticks(123_456_789);
        let offsets = [0, 166_667, 236_112, 5_000_000, 5_069_445];
        let pts: Vec<i64> =
            offsets.iter().map(|offset| timer.next(start + Ticks(*offset)).pts.0).collect();
        assert_eq!(pts, offsets);
    }

    #[test]
    fn places_a_keyframe_once_per_interval_of_elapsed_time() {
        let mut timer = FrameTimer::new(millis(1000));
        let times = [0, 500, 999, 1000, 1500, 2100, 3000, 3100];
        let keyframes: Vec<i64> =
            times.into_iter().filter(|time| timer.next(millis(*time)).keyframe).collect();
        assert_eq!(keyframes, [0, 1000, 2100, 3100]);
    }

    #[test]
    fn places_a_keyframe_on_the_first_frame_after_a_long_pause() {
        let mut timer = FrameTimer::new(millis(1000));
        timer.next(millis(0));
        assert!(timer.next(millis(60_000)).keyframe);
        assert!(!timer.next(millis(60_016)).keyframe);
    }

    #[test]
    fn a_forced_keyframe_restarts_the_interval() {
        let mut timer = FrameTimer::new(millis(1000));
        timer.next(millis(0));
        timer.force_keyframe();
        let keyframes: Vec<i64> = [600, 700, 1100, 1600]
            .into_iter()
            .filter(|time| timer.next(millis(*time)).keyframe)
            .collect();
        assert_eq!(keyframes, [600, 1600]);
    }

    #[test]
    fn moves_repeated_and_backward_times_after_the_previous_frame() {
        let mut timer = FrameTimer::new(millis(1000));
        timer.next(Ticks(100));
        assert_eq!(timer.next(Ticks(200)).pts, Ticks(100));
        let repeated = timer.next(Ticks(200));
        assert_eq!((repeated.pts, repeated.adjusted), (Ticks(101), true));
        let backward = timer.next(Ticks(150));
        assert_eq!((backward.pts, backward.adjusted), (Ticks(102), true));
        assert_eq!(timer.next(Ticks(300)).pts, Ticks(200));
    }

    fn kept(cap: FrameRateCap, times: impl Iterator<Item = i64>) -> usize {
        let mut limiter = FrameRateLimiter::new(cap);
        times.filter(|time| limiter.keep(Ticks(*time))).count()
    }

    #[test]
    fn keeps_every_frame_without_a_cap() {
        assert_eq!(kept(FrameRateCap::Off, (0..500).map(|n| n * 10_000)), 500);
    }

    #[test]
    fn caps_144_hz_to_60_on_average() {
        let count = kept(FrameRateCap::Fps60, (0..1440).map(|n| n * Ticks::PER_SECOND / 144));
        assert!((598..=602).contains(&count), "kept {count}");
    }

    #[test]
    fn keeps_every_frame_of_a_jittery_source_at_the_cap() {
        let jitter = [0, 9_000, -9_000, 4_000];
        let times = (0..600).map(|n| n * 166_667 + jitter[n as usize % 4]);
        assert_eq!(kept(FrameRateCap::Fps60, times), 600);
    }

    #[test]
    fn does_not_let_a_burst_through_after_a_pause() {
        let mut limiter = FrameRateLimiter::new(FrameRateCap::Fps30);
        limiter.keep(millis(0));
        assert!(limiter.keep(millis(5000)));
        assert!(!limiter.keep(millis(5007)));
        assert!(!limiter.keep(millis(5014)));
        assert!(limiter.keep(millis(5034)));
    }
}
