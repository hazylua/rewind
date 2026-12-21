//! Splits the stream of encoded frames into segments.

use crate::index::{FrameEntry, SegmentIndex};
use crate::time::Ticks;

/// Segments are cut at the first keyframe after this long.
pub const SEGMENT_LENGTH: Ticks = Ticks::from_seconds(2);

/// A longer pause than this between frames means nothing was recorded. A window
/// that is only still gets a repeated frame at least once per segment.
const LONGEST_STILL: Ticks = Ticks::from_seconds(3);

/// How long the last frame before a pause counts as shown.
const LAST_FRAME: Ticks = Ticks::from_millis(16);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EncodedFrame {
    pub at: Ticks,
    pub keyframe: bool,
    pub repeat: bool,
    /// Start a segment here even if the current one is short.
    pub cut: bool,
}

#[derive(Debug, Default)]
pub struct Cutter {
    current: Option<SegmentIndex>,
    pictures: u64,
}

impl Cutter {
    /// Goes on counting after an earlier recording that had this many pictures.
    pub fn after(pictures: u64) -> Self {
        Self { current: None, pictures }
    }

    /// Adds a frame. If it starts a new segment, returns the one before it.
    pub fn push(&mut self, frame: EncodedFrame) -> Option<SegmentIndex> {
        let closed = match &self.current {
            Some(current) if frame.keyframe => {
                let is_long = frame.at - current.start >= SEGMENT_LENGTH;
                if frame.cut || is_long { self.close(Some(frame.at)) } else { None }
            }
            _ => None,
        };
        if !frame.repeat {
            self.pictures += 1;
        }
        let entry = FrameEntry {
            at: frame.at,
            number: self.pictures.saturating_sub(1),
            keyframe: frame.keyframe,
            repeat: frame.repeat,
        };
        let current = self.current.get_or_insert_with(|| SegmentIndex {
            start: frame.at,
            end: frame.at,
            frames: Vec::new(),
            audio: None,
        });
        current.frames.push(entry);
        closed
    }

    /// Returns the unfinished segment, if there is one.
    pub fn finish(&mut self) -> Option<SegmentIndex> {
        self.close(None)
    }

    fn close(&mut self, next: Option<Ticks>) -> Option<SegmentIndex> {
        let mut segment = self.current.take()?;
        let last = segment.frames.last()?.at;
        segment.end = match next {
            Some(next) if next - last <= LONGEST_STILL => next,
            _ => last + LAST_FRAME,
        };
        Some(segment)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(millis: i64, keyframe: bool) -> EncodedFrame {
        EncodedFrame { at: Ticks::from_millis(millis), keyframe, repeat: false, cut: false }
    }

    /// Start and end of each segment, in milliseconds.
    fn cut(frames: impl IntoIterator<Item = EncodedFrame>) -> Vec<(f64, f64)> {
        let mut cutter = Cutter::default();
        let mut segments: Vec<_> =
            frames.into_iter().filter_map(|frame| cutter.push(frame)).collect();
        segments.extend(cutter.finish());
        segments.iter().map(|s| (s.start.as_millis_f64(), s.end.as_millis_f64())).collect()
    }

    #[test]
    fn cuts_at_the_first_keyframe_after_two_seconds() {
        let frames = (0..50).map(|n| frame(n * 100, n % 10 == 0));
        assert_eq!(cut(frames), [(0.0, 2000.0), (2000.0, 4000.0), (4000.0, 4916.0)]);
    }

    #[test]
    fn never_cuts_between_keyframes() {
        assert_eq!(cut([frame(0, true), frame(5000, false)]), [(0.0, 5016.0)]);
    }

    #[test]
    fn cuts_a_short_segment_on_request() {
        let requested = EncodedFrame { cut: true, ..frame(700, true) };
        let frames = [frame(0, true), frame(100, false), requested, frame(800, false)];
        assert_eq!(cut(frames), [(0.0, 700.0), (700.0, 816.0)]);
    }

    #[test]
    fn a_pause_belongs_to_no_segment() {
        let frames = [frame(0, true), frame(100, false), frame(60_000, true)];
        assert_eq!(cut(frames), [(0.0, 116.0), (60_000.0, 60_016.0)]);
    }

    #[test]
    fn numbers_only_new_pictures_and_keeps_counting_across_segments() {
        let mut cutter = Cutter::default();
        let repeat = |frame| EncodedFrame { repeat: true, ..frame };
        cutter.push(frame(0, true));
        cutter.push(repeat(frame(10, false)));
        cutter.push(frame(20, false));
        let first = cutter.push(repeat(frame(2000, true))).unwrap();
        cutter.push(frame(2010, false));
        let second = cutter.finish().unwrap();
        let numbers = |s: &SegmentIndex| s.frames.iter().map(|f| f.number).collect::<Vec<_>>();
        assert_eq!(numbers(&first), [0, 0, 1]);
        assert_eq!(numbers(&second), [1, 2]);
    }

    #[test]
    fn without_frames_there_is_no_segment() {
        assert_eq!(Cutter::default().finish(), None);
    }
}
