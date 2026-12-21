//! What is in a segment: every frame with its exact time. Lookups go through
//! this and never divide by a frame rate, because the rate varies.

use crate::time::Ticks;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameEntry {
    /// Time since the first frame of the buffer.
    pub at: Ticks,
    /// Counts new pictures since the start of the buffer. A repeat has the number
    /// of the picture it repeats.
    pub number: u64,
    pub keyframe: bool,
    /// Shows the same picture as the frame before it. Stepping skips these.
    pub repeat: bool,
}

/// The audio packets of a segment. They follow each other without gaps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioRange {
    pub first_sample: i64,
    pub packets: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SegmentIndex {
    pub start: Ticks,
    /// Where the next segment starts, or where recording paused.
    pub end: Ticks,
    /// In order of time. The first is a keyframe.
    pub frames: Vec<FrameEntry>,
    pub audio: Option<AudioRange>,
}

impl SegmentIndex {
    pub fn duration(&self) -> Ticks {
        self.end - self.start
    }

    /// The newest picture shown at `time`, or `None` if this segment has none yet
    /// by then: the picture on screen is from an earlier segment.
    pub fn frame_at(&self, time: Ticks) -> Option<&FrameEntry> {
        let shown = self.frames.partition_point(|frame| frame.at <= time);
        self.frames[..shown].iter().rfind(|frame| !frame.repeat)
    }

    pub fn frame_numbered(&self, number: u64) -> Option<&FrameEntry> {
        let index = self.frames.partition_point(|frame| frame.number < number);
        self.frames[index..].iter().take_while(|frame| frame.number == number).find(|f| !f.repeat)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Frames at uneven times, with 2 and 4 as repeats.
    fn segment() -> SegmentIndex {
        let entry = |millis, number, repeat| FrameEntry {
            at: Ticks::from_millis(millis),
            number,
            keyframe: millis == 100,
            repeat,
        };
        SegmentIndex {
            start: Ticks::from_millis(100),
            end: Ticks::from_millis(500),
            frames: vec![
                entry(100, 7, false),
                entry(107, 8, false),
                entry(114, 8, true),
                entry(300, 9, false),
                entry(302, 9, true),
            ],
            audio: None,
        }
    }

    #[test]
    fn finds_the_picture_on_screen_at_uneven_times() {
        let number = |millis| segment().frame_at(Ticks::from_millis(millis)).map(|f| f.number);
        assert_eq!(number(99), None);
        assert_eq!(number(100), Some(7));
        assert_eq!(number(106), Some(7));
        assert_eq!(number(107), Some(8));
        assert_eq!(number(299), Some(8));
        assert_eq!(number(5000), Some(9));
    }

    #[test]
    fn never_returns_a_repeat() {
        let segment = segment();
        assert_eq!(segment.frame_at(Ticks::from_millis(120)), Some(&segment.frames[1]));
        assert_eq!(segment.frame_numbered(9), Some(&segment.frames[3]));
        assert_eq!(segment.frame_numbered(10), None);
        assert_eq!(segment.frame_numbered(6), None);
    }

    #[test]
    fn a_segment_that_opens_with_a_repeat_has_no_picture_of_its_own_yet() {
        let mut segment = segment();
        segment.frames[0].repeat = true;
        assert_eq!(segment.frame_at(Ticks::from_millis(103)), None);
        assert_eq!(segment.frame_numbered(7), None);
    }
}
