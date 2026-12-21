//! Which frames a clip is copied from. Copying without re-encoding can only start
//! at a keyframe, so the range grows outward until it does.

use std::ops::Range;

use crate::ring::{Segment, SegmentId};
use crate::time::Ticks;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipPart {
    pub segment: SegmentId,
    /// Positions in the segment's list of frames.
    pub frames: Range<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipRange {
    pub start: Ticks,
    pub end: Ticks,
    /// Oldest first, never empty.
    pub parts: Vec<ClipPart>,
}

/// The smallest range of whole keyframe groups that contains `from..to`, limited
/// to what is recorded. `None` if nothing is recorded there.
pub fn snap_outward<'a>(
    segments: impl IntoIterator<Item = &'a Segment>,
    from: Ticks,
    to: Ticks,
) -> Option<ClipRange> {
    let groups: Vec<Group> = segments.into_iter().flat_map(groups).collect();
    let mut chosen = groups.into_iter().filter(|group| group.start < to && group.end > from);
    let first = chosen.next()?;
    let mut range = ClipRange {
        start: first.start,
        end: first.end,
        parts: vec![ClipPart { segment: first.segment, frames: first.frames }],
    };
    for group in chosen {
        range.end = group.end;
        match range.parts.last_mut() {
            Some(part) if part.segment == group.segment => part.frames.end = group.frames.end,
            _ => range.parts.push(ClipPart { segment: group.segment, frames: group.frames }),
        }
    }
    Some(range)
}

/// A keyframe and the frames that need it.
struct Group {
    segment: SegmentId,
    frames: Range<usize>,
    start: Ticks,
    end: Ticks,
}

fn groups(segment: &Segment) -> Vec<Group> {
    let frames = &segment.index.frames;
    let starts: Vec<usize> = (0..frames.len()).filter(|index| frames[*index].keyframe).collect();
    let ends = starts.iter().skip(1).copied().chain([frames.len()]);
    starts
        .iter()
        .zip(ends)
        .map(|(start, end)| Group {
            segment: segment.id,
            frames: *start..end,
            start: frames[*start].at,
            end: frames.get(end).map_or(segment.index.end, |next| next.at),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cutter::{Cutter, EncodedFrame};

    /// Ten seconds at ten frames per second with a keyframe every second.
    fn segments() -> Vec<Segment> {
        let mut cutter = Cutter::default();
        let frame = |n: i64| EncodedFrame {
            at: Ticks::from_millis(n * 100),
            keyframe: n % 10 == 0,
            repeat: false,
            cut: false,
        };
        let mut closed: Vec<_> = (0..100).filter_map(|n| cutter.push(frame(n))).collect();
        closed.extend(cutter.finish());
        let number = |(id, index)| Segment { id: id as u64, index, bytes: 1 };
        closed.into_iter().enumerate().map(number).collect()
    }

    fn snap(from: i64, to: i64) -> Option<ClipRange> {
        snap_outward(&segments(), Ticks::from_millis(from), Ticks::from_millis(to))
    }

    #[test]
    fn grows_outward_to_keyframes() {
        let range = snap(3400, 4200).unwrap();
        assert_eq!((range.start, range.end), (Ticks::from_seconds(3), Ticks::from_seconds(5)));
        assert_eq!(
            range.parts,
            [ClipPart { segment: 1, frames: 10..20 }, ClipPart { segment: 2, frames: 0..10 }]
        );
    }

    #[test]
    fn keeps_a_range_that_is_already_on_keyframes() {
        let range = snap(2000, 4000).unwrap();
        assert_eq!((range.start, range.end), (Ticks::from_seconds(2), Ticks::from_seconds(4)));
        assert_eq!(range.parts, [ClipPart { segment: 1, frames: 0..20 }]);
    }

    #[test]
    fn stops_at_what_is_recorded() {
        let range = snap(-60_000, 60_000).unwrap();
        assert_eq!(range.start, Ticks(0));
        assert_eq!(range.parts.len(), 5);
        assert_eq!(snap(60_000, 70_000), None);
        assert_eq!(snap_outward(&[], Ticks(0), Ticks(1)), None);
    }
}
