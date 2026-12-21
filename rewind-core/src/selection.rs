//! The part of the buffer to export, from one frame to another.

use std::sync::Arc;

use crate::ring::Segment;
use crate::time::Ticks;
use crate::timeline::{Span, frame_at, recorded};

/// Two marked frames. Both are part of the selection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    first: Option<Ticks>,
    last: Option<Ticks>,
}

impl Selection {
    pub fn first(&self) -> Option<Ticks> {
        self.first
    }

    pub fn last(&self) -> Option<Ticks> {
        self.last
    }

    pub fn is_empty(&self) -> bool {
        self.first.is_none() && self.last.is_none()
    }

    /// Marks the first frame. An end before it doesn't make sense any more.
    pub fn mark_first(&mut self, at: Ticks) {
        self.first = Some(at);
        self.last = self.last.filter(|last| *last >= at);
    }

    /// Marks the last frame. A start after it doesn't make sense any more.
    pub fn mark_last(&mut self, at: Ticks) {
        self.last = Some(at);
        self.first = self.first.filter(|first| *first <= at);
    }

    /// Moves the first frame, but not past the last one.
    pub fn move_first(&mut self, at: Ticks) {
        self.first = Some(self.last.map_or(at, |last| last.min(at)));
    }

    /// Moves the last frame, but not to before the first one.
    pub fn move_last(&mut self, at: Ticks) {
        self.last = Some(self.first.map_or(at, |first| first.max(at)));
    }

    /// From the start of the first frame to the end of the last one, once both are
    /// marked.
    pub fn span(&self, segments: &[Arc<Segment>]) -> Option<Span> {
        let (start, last) = (self.first?, self.last?);
        let place = frame_at(segments, last)?;
        let index = &segments[place.segment].index;
        let end = index.frames.get(place.frame + 1).map_or(index.end, |next| next.at);
        Some(Span { start, end })
    }

    /// Drops or moves what isn't in the buffer any more.
    pub fn limit_to(&mut self, segments: &[Arc<Segment>]) {
        let Some(Span { start, .. }) = recorded(segments) else {
            *self = Self::default();
            return;
        };
        self.last = self.last.filter(|last| *last >= start);
        self.first = match self.first {
            // The end was deleted too, so nothing is left of the selection.
            Some(first) if first < start && self.last.is_none() => None,
            first => first.map(|first| first.max(start)),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::{FrameEntry, SegmentIndex};

    fn at(second: i64) -> Ticks {
        Ticks::from_seconds(second)
    }

    /// Ten-second segments with a frame every second.
    fn segments(starts: &[i64]) -> Vec<Arc<Segment>> {
        let segment = |start: &i64| {
            let frame = |n| FrameEntry {
                at: at(start + n),
                number: n as u64,
                keyframe: n == 0,
                repeat: false,
            };
            let frames = (0..10).map(frame).collect();
            let index =
                SegmentIndex { start: at(*start), end: at(start + 10), frames, audio: None };
            Arc::new(Segment { id: *start as u64, index, bytes: 0 })
        };
        starts.iter().map(segment).collect()
    }

    fn marked(first: i64, last: i64) -> Selection {
        Selection { first: Some(at(first)), last: Some(at(last)) }
    }

    #[test]
    fn contains_the_last_frame_to_its_end() {
        let segments = segments(&[0, 10]);
        assert_eq!(marked(3, 5).span(&segments), Some(Span { start: at(3), end: at(6) }));
        assert_eq!(marked(3, 3).span(&segments), Some(Span { start: at(3), end: at(4) }));
        assert_eq!(marked(3, 19).span(&segments), Some(Span { start: at(3), end: at(20) }));
        let mut half = Selection::default();
        half.mark_first(at(3));
        assert_eq!(half.span(&segments), None);
        assert!(!half.is_empty());
    }

    #[test]
    fn a_mark_on_the_wrong_side_starts_over() {
        let mut selection = marked(3, 5);
        selection.mark_first(at(7));
        assert_eq!(selection, Selection { first: Some(at(7)), last: None });
        selection.mark_last(at(4));
        assert_eq!(selection, Selection { first: None, last: Some(at(4)) });
    }

    #[test]
    fn dragging_stops_at_the_other_mark() {
        let mut selection = marked(3, 5);
        selection.move_first(at(9));
        assert_eq!(selection, marked(5, 5));
        selection.move_last(at(1));
        assert_eq!(selection, marked(5, 5));
    }

    #[test]
    fn follows_what_is_left_of_the_buffer() {
        let segments = segments(&[10, 20]);
        let limited = |mut selection: Selection| {
            selection.limit_to(&segments);
            selection
        };
        assert_eq!(limited(marked(12, 15)), marked(12, 15));
        assert_eq!(limited(marked(5, 15)), marked(10, 15));
        assert_eq!(limited(marked(5, 7)), Selection::default());
        let mut selection = marked(12, 15);
        selection.limit_to(&[]);
        assert!(selection.is_empty());
    }
}
