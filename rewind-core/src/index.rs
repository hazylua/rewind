use crate::time::Ticks;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameEntry {
    pub at: Ticks,
    pub number: u64,
    pub keyframe: bool,
    pub repeat: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioRange {
    pub first_sample: i64,
    pub packets: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SegmentIndex {
    pub start: Ticks,
    pub end: Ticks,
    pub frames: Vec<FrameEntry>,
    pub audio: Option<AudioRange>,
}

impl SegmentIndex {
    pub fn duration(&self) -> Ticks {
        self.end - self.start
    }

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
