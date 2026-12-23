use std::ops::Range;
use std::sync::Arc;

use crate::ring::Segment;
use crate::time::Ticks;

const SHORTEST_VIEW: Ticks = Ticks::from_seconds(1);
const SHORTEST_WHOLE: Ticks = Ticks::from_seconds(10);
const CLOSE_UP: Ticks = Ticks::from_seconds(16);
const MOST_GONE: f64 = 0.5;
const TURNED_PAGE: f64 = 0.1;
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

    pub fn fraction(self, time: Ticks) -> f64 {
        (time - self.start).0 as f64 / self.length().0.max(1) as f64
    }

    pub fn at(self, fraction: f64) -> Ticks {
        self.start + scaled(self.length(), fraction)
    }

    fn moved_into(self, limits: Span) -> Span {
        let latest = Ticks((limits.end - self.length()).0.max(limits.start.0));
        let start = Ticks(self.start.0.clamp(limits.start.0, latest.0));
        Span { start, end: start + self.length() }
    }
}

fn scaled(ticks: Ticks, factor: f64) -> Ticks {
    Ticks((ticks.0 as f64 * factor).round() as i64)
}

pub fn recorded(segments: &[Arc<Segment>]) -> Option<Span> {
    let (first, last) = (segments.first()?, segments.last()?);
    Some(Span { start: first.index.start, end: last.index.end })
}

pub fn gaps(segments: &[Arc<Segment>]) -> impl Iterator<Item = Span> {
    segments
        .windows(2)
        .map(|pair| Span { start: pair[0].index.end, end: pair[1].index.start })
        .filter(|gap| gap.start < gap.end)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimelineView {
    length: Option<Ticks>,
    held: Option<Ticks>,
}

impl TimelineView {
    pub fn close_up() -> Self {
        Self { length: Some(CLOSE_UP), held: None }
    }

    pub fn of_everything() -> Self {
        Self { length: None, held: None }
    }

    pub fn set_length(&mut self, length: Ticks) {
        self.length = Some(length.max(SHORTEST_VIEW));
    }

    pub fn follows_newest(&self) -> bool {
        self.held.is_none()
    }

    pub fn follow_newest(&mut self) {
        self.held = None;
    }

    pub fn hold(&mut self, recorded: Span) {
        self.held = Some(self.visible(recorded).start);
    }

    pub fn visible(&self, recorded: Span) -> Span {
        let whole = whole(recorded);
        let length = self.length.map_or(whole.length(), |length| length.min(whole.length()));
        let latest = whole.end - length;
        let start = self.held.map_or(latest, |held| {
            let earliest = whole.start - scaled(length, MOST_GONE);
            Ticks(held.0.clamp(earliest.0, latest.0))
        });
        Span { start, end: start + length }
    }

    pub fn zoom(&mut self, recorded: Span, factor: f64, around: Ticks) {
        let (whole, visible) = (whole(recorded), self.visible(recorded));
        let length = scaled(visible.length(), 1.0 / factor).max(SHORTEST_VIEW).min(whole.length());
        self.length = Some(length).filter(|length| *length < whole.length());
        if self.held.is_some() {
            let start = around - scaled(length, visible.fraction(around));
            self.held = Some(Span { start, end: start + length }.moved_into(whole).start);
        }
    }

    pub fn pan(&mut self, recorded: Span, by: Ticks) {
        self.move_to(recorded, self.visible(recorded).start + by);
    }

    pub fn move_to(&mut self, recorded: Span, start: Ticks) {
        let (whole, visible) = (whole(recorded), self.visible(recorded));
        let earliest = visible.start.min(whole.start);
        let latest = whole.end - visible.length();
        self.held = Some(Ticks(start.0.clamp(earliest.0, latest.0)));
    }

    pub fn is_at_newest(&self, recorded: Span) -> bool {
        self.visible(recorded).end >= whole(recorded).end
    }

    pub fn reveal(&mut self, recorded: Span, time: Ticks) {
        let visible = self.visible(recorded);
        let before = if time < visible.start {
            1.0 - TURNED_PAGE
        } else if time > visible.end {
            TURNED_PAGE
        } else {
            return;
        };
        self.move_to(recorded, time - scaled(visible.length(), before));
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Thumb {
    pub start: f64,
    pub length: f64,
}

impl Thumb {
    pub fn new(recorded: Span, visible: Span, shortest: f64) -> Self {
        let whole = whole(recorded);
        let length = (visible.length().0 as f64 / whole.length().0 as f64).clamp(shortest, 1.0);
        let room = (whole.length() - visible.length()).0.max(1) as f64;
        let before = ((visible.start - whole.start).0 as f64 / room).clamp(0.0, 1.0);
        Self { start: before * (1.0 - length), length }
    }

    pub fn moved_by(self, recorded: Span, visible: Span, fraction: f64) -> Ticks {
        let hidden = whole(recorded).length() - visible.length();
        scaled(hidden, fraction / (1.0 - self.length).max(f64::EPSILON))
    }
}

fn whole(recorded: Span) -> Span {
    let end = recorded.end.max(recorded.start + SHORTEST_WHOLE);
    Span { start: recorded.start, end }
}

pub fn ruler_step(visible: Span, labels: f64) -> Ticks {
    let room = visible.length().as_millis_f64() / labels.max(1.0);
    let step = RULER_STEPS.iter().find(|step| **step as f64 >= room);
    Ticks::from_millis(*step.unwrap_or(&RULER_STEPS[RULER_STEPS.len() - 1]))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub segment: usize,
    pub frame: usize,
}

pub fn frame_at(segments: &[Arc<Segment>], time: Ticks) -> Option<Place> {
    let started = segments.partition_point(|segment| segment.index.start <= time);
    let segment = started.saturating_sub(1);
    let frames = &segments.get(segment)?.index.frames;
    let shown = frames.partition_point(|frame| frame.at <= time);
    Some(Place { segment, frame: shown.saturating_sub(1) })
}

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

pub fn keyframe_before(segments: &[Arc<Segment>], place: Place) -> Place {
    let frames = &segments[place.segment].index.frames;
    let frame = frames[..=place.frame].iter().rposition(|frame| frame.keyframe).unwrap_or(0);
    Place { frame, ..place }
}

pub fn group_around(segments: &[Arc<Segment>], place: Place) -> Range<usize> {
    let frames = &segments[place.segment].index.frames;
    let next = frames[place.frame + 1..].iter().position(|frame| frame.keyframe);
    let end = next.map_or(frames.len(), |after| place.frame + 1 + after);
    keyframe_before(segments, place).frame..end
}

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

pub fn timecode(time: Ticks) -> String {
    let millis = time.0.max(0) / Ticks::from_millis(1).0;
    let (seconds, millis) = (millis / 1000, millis % 1000);
    let (minutes, seconds) = (seconds / 60, seconds % 60);
    format!("{}:{:02}:{seconds:02}.{millis:03}", minutes / 60, minutes % 60)
}

pub fn ruler_label(time: Ticks, step: Ticks) -> String {
    let full = timecode(time);
    let whole_hours = time.0 / Ticks::from_seconds(3600).0;
    let short = if whole_hours > 0 { &full[..] } else { full.strip_prefix("0:").unwrap_or(&full) };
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
    fn a_clip_is_shown_whole_until_zoomed() {
        let mut view = TimelineView::of_everything();
        assert_eq!(view.visible(span(0, 60)), span(0, 60));
        assert_eq!(view.visible(span(5, 7)), span(5, 15));
        view.pan(span(0, 60), Ticks::from_seconds(10));
        assert_eq!(view.visible(span(0, 60)), span(0, 60));
    }

    #[test]
    fn follows_the_newest_until_held() {
        let mut view = TimelineView::close_up();
        assert_eq!(view.visible(span(0, 12)), span(0, 12));
        assert_eq!(view.visible(span(0, 60)), span(44, 60));
        assert_eq!(view.visible(span(5, 70)), span(54, 70));
        view.hold(span(5, 70));
        assert_eq!(view.visible(span(30, 95)), span(54, 70));
        view.follow_newest();
        assert_eq!(view.visible(span(30, 95)), span(79, 95));
    }

    #[test]
    fn a_wider_window_shows_more_from_the_same_start() {
        let mut view = TimelineView::close_up();
        view.move_to(span(0, 60), Ticks::from_seconds(10));
        view.set_length(Ticks::from_seconds(30));
        assert_eq!(view.visible(span(0, 60)), span(10, 40));
    }

    #[test]
    fn what_is_held_stays_put_until_half_of_it_is_gone() {
        let mut view = TimelineView::close_up();
        view.move_to(span(0, 60), Ticks(0));
        assert_eq!(view.visible(span(6, 66)), span(0, 16));
        view.pan(span(6, 66), Ticks::from_seconds(-3));
        assert_eq!(view.visible(span(6, 66)), span(0, 16));
        assert_eq!(view.visible(span(20, 80)), span(12, 28));
    }

    #[test]
    fn zooms_around_the_pointer_and_back_out() {
        let mut view = TimelineView::of_everything();
        let (whole, around) = (span(0, 60), Ticks::from_seconds(15));
        view.hold(whole);
        view.zoom(whole, 2.0, around);
        let visible = view.visible(whole);
        assert_eq!(visible.length(), Ticks::from_seconds(30));
        assert!((visible.fraction(around) - 0.25).abs() < 1e-6);
        view.zoom(whole, 1000.0, around);
        assert_eq!(view.visible(whole).length(), SHORTEST_VIEW);
        view.zoom(whole, 0.0001, around);
        assert_eq!(view.visible(whole), whole);
    }

    #[test]
    fn zooming_while_live_stays_at_the_newest() {
        let mut view = TimelineView::close_up();
        view.zoom(span(0, 60), 2.0, Ticks::from_seconds(46));
        assert_eq!(view.visible(span(0, 60)), span(52, 60));
        assert!(view.follows_newest());
    }

    #[test]
    fn scrolls_within_the_recording() {
        let mut view = TimelineView::close_up();
        view.pan(span(0, 60), Ticks::from_seconds(-1000));
        assert_eq!(view.visible(span(0, 60)), span(0, 16));
        assert!(!view.is_at_newest(span(0, 60)));
        view.pan(span(0, 60), Ticks::from_seconds(1000));
        assert_eq!(view.visible(span(0, 60)), span(44, 60));
        assert!(view.is_at_newest(span(0, 60)));
    }

    #[test]
    fn a_moment_outside_turns_the_page() {
        let mut view = TimelineView::of_everything();
        view.hold(span(0, 60));
        view.zoom(span(0, 60), 3.0, Ticks(0));
        view.reveal(span(0, 60), Ticks::from_seconds(20));
        assert_eq!(view.visible(span(0, 60)), span(0, 20));
        view.reveal(span(0, 60), Ticks::from_seconds(22));
        assert_eq!(view.visible(span(0, 60)), span(20, 40));
        view.reveal(span(0, 60), Ticks::from_seconds(19));
        assert_eq!(view.visible(span(0, 60)), span(1, 21));
    }

    #[test]
    fn the_thumb_reaches_both_ends_even_at_its_shortest() {
        let (recorded, at) = (span(0, 600), |start| span(start, start + 10));
        let thumb = |start| Thumb::new(recorded, at(start), 0.1);
        assert_eq!(thumb(0), Thumb { start: 0.0, length: 0.1 });
        assert_eq!(thumb(590), Thumb { start: 0.9, length: 0.1 });
        assert_eq!(thumb(0).moved_by(recorded, at(0), 0.9), Ticks::from_seconds(590));
        assert_eq!(Thumb::new(recorded, recorded, 0.1), Thumb { start: 0.0, length: 1.0 });
    }

    #[test]
    fn finds_frames_by_time() {
        let segments = segments(&[0, 2, 10]);
        let place = |segment, frame| Some(Place { segment, frame });
        assert_eq!(frame_at(&segments, Ticks::from_millis(-50)), place(0, 0));
        assert_eq!(frame_at(&segments, Ticks::from_millis(2350)), place(1, 3));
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
