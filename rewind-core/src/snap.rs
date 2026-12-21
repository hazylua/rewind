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

/// Exactly the selected frames.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExactCut {
    /// The first frames, unless they start at a keyframe. They have to be encoded
    /// again, because they need frames from before the selection.
    pub lead: Option<Lead>,
    /// The rest is copied. `start` and `end` include the lead.
    pub copied: ClipRange,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lead {
    pub segment: SegmentId,
    /// Where decoding has to start.
    pub keyframe: usize,
    pub frames: Range<usize>,
}

/// From the frame on screen at `from` to the last one before `to`. The end needs no
/// encoding, because no frame needs a later one. `None` if part of that isn't recorded.
pub fn cut_exactly<'a>(
    segments: impl IntoIterator<Item = &'a Segment> + Clone,
    from: Ticks,
    to: Ticks,
) -> Option<ExactCut> {
    let mut range = snap_outward(segments.clone(), from, to)?;
    if range.start > from || range.end < to {
        return None;
    }
    let frames = |id| {
        let mut segments = segments.clone().into_iter();
        segments.find(|segment| segment.id == id).map(|segment| &segment.index.frames)
    };

    let last = range.parts.last_mut()?;
    last.frames.end = frames(last.segment)?.partition_point(|frame| frame.at < to);
    range.end = to;

    let first = range.parts.first_mut()?;
    let of_first = frames(first.segment)?;
    let keyframe = first.frames.start;
    let start = of_first.partition_point(|frame| frame.at <= from).checked_sub(1)?.max(keyframe);
    range.start = of_first.get(start)?.at;
    if start == keyframe {
        return Some(ExactCut { lead: None, copied: range });
    }
    let next = (start..first.frames.end).find(|position| of_first[*position].keyframe);
    let end = next.unwrap_or(first.frames.end);
    let lead = Lead { segment: first.segment, keyframe, frames: start..end };
    // Stays even if it's empty now, since it says where the lead's sound is.
    first.frames.start = end;
    Some(ExactCut { lead: Some(lead), copied: range })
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

    fn cut(from: i64, to: i64) -> Option<ExactCut> {
        cut_exactly(&segments(), Ticks::from_millis(from), Ticks::from_millis(to))
    }

    #[test]
    fn an_exact_cut_encodes_only_up_to_the_first_keyframe() {
        let found = cut(300, 4300).unwrap();
        assert_eq!(found.lead, Some(Lead { segment: 0, keyframe: 0, frames: 3..10 }));
        let part = |segment, frames| ClipPart { segment, frames };
        assert_eq!(found.copied.parts, [part(0, 10..20), part(1, 0..20), part(2, 0..3)]);
        assert_eq!(found.copied.start, Ticks::from_millis(300));
        assert_eq!(found.copied.end, Ticks::from_millis(4300));
    }

    #[test]
    fn a_cut_at_a_keyframe_encodes_nothing() {
        let found = cut(1000, 1200).unwrap();
        assert_eq!(found.lead, None);
        assert_eq!(found.copied.parts, [ClipPart { segment: 0, frames: 10..12 }]);
    }

    #[test]
    fn a_cut_within_one_group_or_of_one_frame_copies_nothing() {
        for (from, to, frames) in [(1300, 1700, 13..17), (1900, 2000, 19..20)] {
            let found = cut(from, to).unwrap();
            assert_eq!(found.lead.unwrap(), Lead { segment: 0, keyframe: 10, frames });
            assert!(found.copied.parts.iter().all(|part| part.frames.is_empty()));
        }
    }

    #[test]
    fn a_cut_of_something_that_is_gone_fails() {
        assert_eq!(cut(9000, 11000), None);
        assert_eq!(cut(-100, 1000), None);
    }
}
