//! What the timeline shows and which recorded frame belongs to a point on it.

use std::ops::Range;
use std::sync::Arc;

use crate::ring::Segment;
use crate::time::Ticks;

/// The most the timeline zooms in.
const SHORTEST_VIEW: Ticks = Ticks::from_seconds(1);
/// What an almost empty buffer is shown as, so that its first seconds don't
/// fill the whole width.
const SHORTEST_WHOLE: Ticks = Ticks::from_seconds(10);
/// Distances between the ruler's labels, in milliseconds.
const RULER_STEPS: [i64; 16] = [
    100, 200, 500, 1000, 2000, 5000, 10_000, 15_000, 30_000, 60_000, 120_000, 300_000, 600_000,
    1_800_000, 3_600_000, 7_200_000,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: Ticks,
    pub end: Ticks,
}

impl Span {
    pub fn length(self) -> Ticks {
        self.end - self.start
    }

    /// Where `time` is, from 0 at the start to 1 at the end.
    pub fn fraction(self, time: Ticks) -> f64 {
        (time - self.start).0 as f64 / self.length().0.max(1) as f64
    }

    /// The opposite of `fraction`.
    pub fn at(self, fraction: f64) -> Ticks {
        self.start + scaled(self.length(), fraction)
    }

    /// Moves the span as little as possible so that it lies within `limits`.
    fn moved_into(self, limits: Span) -> Span {
        let latest = Ticks((limits.end - self.length()).0.max(limits.start.0));
        let start = Ticks(self.start.0.clamp(limits.start.0, latest.0));
        Span { start, end: start + self.length() }
    }
}

fn scaled(ticks: Ticks, factor: f64) -> Ticks {
    Ticks((ticks.0 as f64 * factor).round() as i64)
}

/// From the oldest to the newest recorded moment.
pub fn recorded(segments: &[Arc<Segment>]) -> Option<Span> {
    let (first, last) = (segments.first()?, segments.last()?);
    Some(Span { start: first.index.start, end: last.index.end })
}

/// Where nothing was recorded in between.
pub fn gaps(segments: &[Arc<Segment>]) -> impl Iterator<Item = Span> {
    segments
        .windows(2)
        .map(|pair| Span { start: pair[0].index.end, end: pair[1].index.start })
        .filter(|gap| gap.start < gap.end)
}

/// The part of the timeline on screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TimelineView {
    /// `None` shows everything, however much that becomes.
    zoomed: Option<Span>,
}

impl TimelineView {
    pub fn is_zoomed(&self) -> bool {
        self.zoomed.is_some()
    }

    pub fn visible(&self, recorded: Span) -> Span {
        let whole = whole(recorded);
        self.zoomed.map_or(whole, |zoomed| zoomed.moved_into(whole))
    }

    /// Shows `factor` times as much detail, with `around` staying where it is.
    pub fn zoom(&mut self, recorded: Span, factor: f64, around: Ticks) {
        let (whole, visible) = (whole(recorded), self.visible(recorded));
        let length = scaled(visible.length(), 1.0 / factor).max(SHORTEST_VIEW);
        if length >= whole.length() {
            self.zoomed = None;
            return;
        }
        let start = around - scaled(length, visible.fraction(around));
        self.zoomed = Some(Span { start, end: start + length }.moved_into(whole));
    }

    pub fn pan(&mut self, recorded: Span, by: Ticks) {
        if let Some(zoomed) = &mut self.zoomed {
            let moved = Span { start: zoomed.start + by, end: zoomed.end + by };
            *zoomed = moved.moved_into(whole(recorded));
        }
    }

    /// Scrolls only as far as needed to have `time` on screen.
    pub fn reveal(&mut self, recorded: Span, time: Ticks) {
        let visible = self.visible(recorded);
        if time < visible.start {
            self.pan(recorded, time - visible.start);
        } else if time > visible.end {
            self.pan(recorded, time - visible.end);
        }
    }
}

fn whole(recorded: Span) -> Span {
    let end = recorded.end.max(recorded.start + SHORTEST_WHOLE);
    Span { start: recorded.start, end }
}

/// The distance between labels on a ruler that has room for `labels` of them.
pub fn ruler_step(visible: Span, labels: f64) -> Ticks {
    let room = visible.length().as_millis_f64() / labels.max(1.0);
    let step = RULER_STEPS.iter().find(|step| **step as f64 >= room);
    Ticks::from_millis(*step.unwrap_or(&RULER_STEPS[RULER_STEPS.len() - 1]))
}

/// A recorded frame, as positions in the list of segments and in the segment's
/// list of frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub segment: usize,
    pub frame: usize,
}

/// The frame on screen at `time`. Before the first frame that is the first one,
/// and in a gap the last one before it.
pub fn frame_at(segments: &[Arc<Segment>], time: Ticks) -> Option<Place> {
    let started = segments.partition_point(|segment| segment.index.start <= time);
    let segment = started.saturating_sub(1);
    let frames = &segments.get(segment)?.index.frames;
    let shown = frames.partition_point(|frame| frame.at <= time);
    Some(Place { segment, frame: shown.saturating_sub(1) })
}

/// The keyframe closest to `time`.
pub fn nearest_keyframe(segments: &[Arc<Segment>], time: Ticks) -> Option<Place> {
    let around = frame_at(segments, time)?.segment;
    let distance = |place: &Place| {
        let at = segments[place.segment].index.frames[place.frame].at;
        (at - time).0.abs()
    };
    let last = (around + 1).min(segments.len() - 1);
    (around..=last)
        .flat_map(|segment| {
            let frames = segments[segment].index.frames.iter().enumerate();
            frames.filter(|(_, f)| f.keyframe).map(move |(frame, _)| Place { segment, frame })
        })
        .min_by_key(distance)
}

/// The keyframe that decoding has to start from to show `place`.
pub fn keyframe_before(segments: &[Arc<Segment>], place: Place) -> Place {
    let frames = &segments[place.segment].index.frames;
    let frame = frames[..=place.frame].iter().rposition(|frame| frame.keyframe).unwrap_or(0);
    Place { frame, ..place }
}

/// The frames that decode from one keyframe, the group that `place` is in.
pub fn group_around(segments: &[Arc<Segment>], place: Place) -> Range<usize> {
    let frames = &segments[place.segment].index.frames;
    let next = frames[place.frame + 1..].iter().position(|frame| frame.keyframe);
    let end = next.map_or(frames.len(), |after| place.frame + 1 + after);
    keyframe_before(segments, place).frame..end
}

/// Where the picture that `place` shows was new. A repeat shows an earlier one,
/// which may not be in the buffer any more: then this is `place` itself.
pub fn picture_at(segments: &[Arc<Segment>], place: Place) -> Place {
    let entry = &segments[place.segment].index.frames[place.frame];
    if !entry.repeat {
        return place;
    }
    let original = previous_picture(segments, place);
    let is_same =
        |found: &Place| segments[found.segment].index.frames[found.frame].number == entry.number;
    original.filter(is_same).unwrap_or(place)
}

/// The next new picture after `place`, or the one before the picture it shows.
/// Repeats are skipped. `None` at the end of the buffer.
pub fn step(segments: &[Arc<Segment>], place: Place, forward: bool) -> Option<Place> {
    if forward {
        next_picture(segments, place)
    } else {
        previous_picture(segments, picture_at(segments, place))
    }
}

fn next_picture(segments: &[Arc<Segment>], after: Place) -> Option<Place> {
    let mut from = after.frame + 1;
    for (segment, entry) in segments.iter().enumerate().skip(after.segment) {
        if let Some(found) = entry.index.frames[from..].iter().position(|frame| !frame.repeat) {
            return Some(Place { segment, frame: from + found });
        }
        from = 0;
    }
    None
}

fn previous_picture(segments: &[Arc<Segment>], before: Place) -> Option<Place> {
    let mut until = before.frame;
    for segment in (0..=before.segment).rev() {
        let frames = &segments[segment].index.frames;
        if let Some(frame) = frames[..until].iter().rposition(|frame| !frame.repeat) {
            return Some(Place { segment, frame });
        }
        until = segment.checked_sub(1).map_or(0, |before| segments[before].index.frames.len());
    }
    None
}

/// Hours, minutes, seconds and milliseconds, such as `0:04:09.250`.
pub fn timecode(time: Ticks) -> String {
    let millis = time.0.max(0) / Ticks::from_millis(1).0;
    let (seconds, millis) = (millis / 1000, millis % 1000);
    let (minutes, seconds) = (seconds / 60, seconds % 60);
    format!("{}:{:02}:{seconds:02}.{millis:03}", minutes / 60, minutes % 60)
}

/// A ruler's label: as short as `step` allows.
pub fn ruler_label(time: Ticks, step: Ticks) -> String {
    let full = timecode(time);
    let whole_hours = time.0 / Ticks::from_seconds(3600).0;
    let short = if whole_hours > 0 { &full[..] } else { full.strip_prefix("0:").unwrap_or(&full) };
    // Tenths are only there when the labels are closer than a second.
    let end = if step < Ticks::from_seconds(1) { 2 } else { 4 };
    short[..short.len() - end].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::{FrameEntry, SegmentIndex};

    fn span(start: i64, end: i64) -> Span {
        Span { start: Ticks::from_seconds(start), end: Ticks::from_seconds(end) }
    }

    /// Two-second segments with a frame every 100 ms and a keyframe every second.
    fn segments(starts: &[i64]) -> Vec<Arc<Segment>> {
        let segment = |(id, start): (usize, &i64)| {
            let start = Ticks::from_seconds(*start);
            let frame = |n: i64| FrameEntry {
                at: start + Ticks::from_millis(n * 100),
                number: n as u64,
                keyframe: n % 10 == 0,
                repeat: false,
            };
            let index = SegmentIndex {
                start,
                end: start + Ticks::from_seconds(2),
                frames: (0..20).map(frame).collect(),
                audio: None,
            };
            Arc::new(Segment { id: id as u64, index, bytes: 0 })
        };
        starts.iter().enumerate().map(segment).collect()
    }

    #[test]
    fn shows_everything_until_zoomed() {
        let mut view = TimelineView::default();
        assert_eq!(view.visible(span(0, 60)), span(0, 60));
        assert_eq!(view.visible(span(5, 90)), span(5, 90));
        assert_eq!(view.visible(span(5, 7)), span(5, 15));
        view.pan(span(0, 60), Ticks::from_seconds(10));
        assert_eq!(view.visible(span(0, 60)), span(0, 60));
    }

    #[test]
    fn zooms_around_the_pointer_and_back_out() {
        let mut view = TimelineView::default();
        let around = Ticks::from_seconds(15);
        view.zoom(span(0, 60), 2.0, around);
        let visible = view.visible(span(0, 60));
        assert_eq!(visible.length(), Ticks::from_seconds(30));
        assert!((visible.fraction(around) - 0.25).abs() < 1e-6);
        view.zoom(span(0, 60), 1000.0, around);
        assert_eq!(view.visible(span(0, 60)).length(), SHORTEST_VIEW);
        view.zoom(span(0, 60), 0.0001, around);
        assert!(!view.is_zoomed());
    }

    #[test]
    fn stays_within_the_recording_as_it_moves_on() {
        let mut view = TimelineView::default();
        view.zoom(span(0, 60), 6.0, Ticks(0));
        assert_eq!(view.visible(span(0, 60)), span(0, 10));
        view.pan(span(0, 60), Ticks::from_seconds(1000));
        assert_eq!(view.visible(span(0, 60)), span(50, 60));
        view.reveal(span(0, 60), Ticks::from_seconds(45));
        assert_eq!(view.visible(span(0, 60)), span(45, 55));
        // The oldest part was deleted in the meantime.
        assert_eq!(view.visible(span(50, 110)), span(50, 60));
    }

    #[test]
    fn finds_frames_by_time() {
        let segments = segments(&[0, 2, 10]);
        let place = |segment, frame| Some(Place { segment, frame });
        assert_eq!(frame_at(&segments, Ticks::from_millis(-50)), place(0, 0));
        assert_eq!(frame_at(&segments, Ticks::from_millis(2350)), place(1, 3));
        // In the gap, and past the end.
        assert_eq!(frame_at(&segments, Ticks::from_seconds(7)), place(1, 19));
        assert_eq!(frame_at(&segments, Ticks::from_seconds(99)), place(2, 19));
        assert_eq!(frame_at(&[], Ticks(0)), None);
    }

    #[test]
    fn finds_keyframes() {
        let segments = segments(&[0, 2, 10]);
        let place = |segment, frame| Place { segment, frame };
        assert_eq!(nearest_keyframe(&segments, Ticks::from_millis(1400)), Some(place(0, 10)));
        assert_eq!(nearest_keyframe(&segments, Ticks::from_millis(1600)), Some(place(1, 0)));
        assert_eq!(nearest_keyframe(&segments, Ticks::from_seconds(9)), Some(place(2, 0)));
        assert_eq!(keyframe_before(&segments, place(1, 19)), place(1, 10));
        assert_eq!(keyframe_before(&segments, place(1, 9)), place(1, 0));
    }

    /// Segments whose frames are 100 ms apart. A keyframe is `K`, or `k` if it's a
    /// repeat. Other frames are `n`, or `r` if they are a repeat.
    fn with_repeats(segments: &[&str]) -> Vec<Arc<Segment>> {
        let (mut at, mut number) = (Ticks(0), 0);
        let segment = |(id, kinds): (usize, &&str)| {
            let start = at;
            let frame = |kind: char| {
                let repeat = matches!(kind, 'k' | 'r');
                number += u64::from(!repeat);
                let entry = FrameEntry { at, number, keyframe: matches!(kind, 'K' | 'k'), repeat };
                at = at + Ticks::from_millis(100);
                entry
            };
            let frames = kinds.chars().map(frame).collect();
            let index = SegmentIndex { start, end: at, frames, audio: None };
            Arc::new(Segment { id: id as u64, index, bytes: 0 })
        };
        segments.iter().enumerate().map(segment).collect()
    }

    fn walk(segments: &[Arc<Segment>], from: Place, forward: bool) -> Vec<(usize, usize)> {
        let places = std::iter::successors(Some(from), |place| step(segments, *place, forward));
        places.map(|place| (place.segment, place.frame)).collect()
    }

    #[test]
    fn steps_visit_every_new_picture_once_in_both_directions() {
        // The middle segment has nothing new in it.
        let segments = with_repeats(&["KnrnKr", "krrk", "krnK"]);
        let mut pictures = vec![(0, 0), (0, 1), (0, 3), (0, 4), (2, 2), (2, 3)];
        assert_eq!(walk(&segments, Place { segment: 0, frame: 0 }, true), pictures);
        pictures.reverse();
        assert_eq!(walk(&segments, Place { segment: 2, frame: 3 }, false), pictures);
    }

    #[test]
    fn a_step_back_from_a_repeat_leaves_the_picture_on_screen() {
        let segments = with_repeats(&["Knrr", "kr"]);
        let repeat = Place { segment: 1, frame: 1 };
        assert_eq!(picture_at(&segments, repeat), Place { segment: 0, frame: 1 });
        assert_eq!(step(&segments, repeat, false), Some(Place { segment: 0, frame: 0 }));
        assert_eq!(step(&segments, repeat, true), None);
        // The picture it repeats has been deleted.
        let rest = &segments[1..];
        let repeat = Place { segment: 0, frame: 1 };
        assert_eq!(picture_at(rest, repeat), repeat);
        assert_eq!(step(rest, repeat, false), None);
    }

    #[test]
    fn finds_the_group_of_a_frame() {
        let segments = with_repeats(&["KnnKn"]);
        let group = |frame| group_around(&segments, Place { segment: 0, frame });
        assert_eq!((group(0), group(2)), (0..3, 0..3));
        assert_eq!((group(3), group(4)), (3..5, 3..5));
    }

    #[test]
    fn finds_gaps() {
        let segments = segments(&[0, 2, 10]);
        assert_eq!(gaps(&segments).collect::<Vec<_>>(), [span(4, 10)]);
        assert_eq!(recorded(&segments), Some(span(0, 12)));
    }

    #[test]
    fn labels_the_ruler() {
        assert_eq!(ruler_step(span(0, 60), 10.0), Ticks::from_seconds(10));
        assert_eq!(ruler_step(span(0, 1), 10.0), Ticks::from_millis(100));
        let label =
            |millis, step| ruler_label(Ticks::from_millis(millis), Ticks::from_millis(step));
        assert_eq!(label(65_000, 1000), "01:05");
        assert_eq!(label(65_500, 500), "01:05.5");
        assert_eq!(label(3_665_000, 1000), "1:01:05");
        assert_eq!(timecode(Ticks::from_millis(249_250)), "0:04:09.250");
    }
}
