//! Shows single frames, and keeps the ones around the playhead decoded so that
//! stepping is quick.

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

use ffmpeg_next::{Error, frame};
use rewind_core::placement::Size;
use rewind_core::ring::{Segment, SegmentId};
use rewind_core::time::Ticks;
use rewind_core::timeline::{Place, group_around};

use super::Picture;
use super::reader::{Decoded, PictureMaker, SegmentReader};

/// The most the decoded frames take. That is two seconds at 120 new frames per
/// second in a window of usual size.
const BUDGET: usize = 256 << 20;

/// The frames of a segment that decode from one keyframe.
type Group = (SegmentId, Range<usize>);

pub struct Frames {
    reader: SegmentReader,
    pictures: PictureMaker,
    cache: Cache,
    /// Groups around the playhead that have been decoded to their end.
    loaded: Vec<Group>,
}

impl Frames {
    pub fn new(reader: SegmentReader) -> Self {
        let (pictures, cache) = (PictureMaker::default(), Cache::new(BUDGET));
        Self { reader, pictures, cache, loaded: Vec::new() }
    }

    /// The picture at `place`. `None` if `interrupted` before it was decoded.
    pub fn show(
        &mut self,
        segments: &[Arc<Segment>],
        place: Place,
        room: Size,
        mut interrupted: impl FnMut() -> bool,
    ) -> Result<Option<Picture>, Error> {
        let segment = &segments[place.segment];
        self.cache.center = segment.index.frames[place.frame].at;
        if let Some(small) = self.cache.frames.get(&(segment.id, place.frame)) {
            return self.pictures.color(small).map(Some);
        }
        let first = group_around(segments, place).start;
        self.go_into(segment, first..place.frame + 1)?;
        while let Some(decoded) = self.reader.next()? {
            if decoded.position == place.frame {
                let small = self.pictures.shrink(decoded, room)?;
                let picture = self.pictures.color(&small)?;
                self.cache.insert(segment.id, place.frame, small);
                return Ok(Some(picture));
            }
            self.keep(segment.id, decoded, room)?;
            if interrupted() {
                return Ok(None);
            }
        }
        Err(Error::InvalidData)
    }

    /// Decodes one more frame that a step may need soon: first the group around
    /// `place`, then the group before it if `place` is in the first third, or the
    /// one after it if it's in the last third. Returns false once all are there.
    pub fn prepare(
        &mut self,
        segments: &[Arc<Segment>],
        place: Place,
        room: Size,
    ) -> Result<bool, Error> {
        let wanted = groups_near(segments, place);
        let group = |(at, frames): &(usize, Range<usize>)| (segments[*at].id, frames.clone());
        self.loaded.retain(|loaded| wanted.iter().any(|near| group(near) == *loaded));
        let missing = wanted.iter().find(|near| !self.loaded.contains(&group(near)));
        let Some((at, frames)) = missing else { return Ok(false) };
        let segment = &segments[*at];
        self.go_into(segment, frames.clone())?;
        let decoded = self.reader.next()?.ok_or(Error::InvalidData)?;
        if decoded.position + 1 >= frames.end {
            self.loaded.push((segment.id, frames.clone()));
        }
        self.keep(segment.id, decoded, room)?;
        Ok(true)
    }

    /// Forgets every picture, for a different size.
    pub fn clear(&mut self) {
        self.cache.frames.clear();
        self.cache.bytes = 0;
        self.loaded.clear();
        self.reader.close();
    }

    /// Lets go of the file, but keeps the pictures.
    pub fn close_file(&mut self) {
        self.reader.close();
    }

    /// Continues where the reader is if that is in `frames`, and otherwise at their
    /// start, which is a keyframe.
    fn go_into(&mut self, segment: &Arc<Segment>, frames: Range<usize>) -> Result<(), Error> {
        let next = self.reader.next_position();
        if next.is_some_and(|(id, next)| id == segment.id && frames.contains(&next)) {
            return Ok(());
        }
        self.reader.go_to(segment, frames.start)
    }

    /// No step ever goes to a repeat, so those aren't worth keeping.
    fn keep(&mut self, segment: SegmentId, decoded: Decoded, room: Size) -> Result<(), Error> {
        if !decoded.entry.repeat {
            let position = decoded.position;
            let small = self.pictures.shrink(decoded, room)?;
            self.cache.insert(segment, position, small);
        }
        Ok(())
    }
}

/// The groups that steps from `place` may soon reach, the most urgent first, with
/// the position of their segment.
fn groups_near(segments: &[Arc<Segment>], place: Place) -> Vec<(usize, Range<usize>)> {
    let group = group_around(segments, place);
    let into = (place.frame - group.start) * 3;
    let length = group.len();
    let mut near = vec![place];
    if into <= length {
        let last = |segment: usize| segments[segment].index.frames.len().checked_sub(1);
        near.extend(match group.start.checked_sub(1) {
            Some(frame) => Some(Place { frame, ..place }),
            None => place
                .segment
                .checked_sub(1)
                .and_then(|segment| last(segment).map(|frame| Place { segment, frame })),
        });
    }
    if into >= length * 2 {
        let segment = place.segment + 1;
        if group.end < segments[place.segment].index.frames.len() {
            near.push(Place { frame: group.end, ..place });
        } else if segment < segments.len() {
            near.push(Place { segment, frame: 0 });
        }
    }
    near.into_iter().map(|place| (place.segment, group_around(segments, place))).collect()
}

/// A frame in the size of the window's picture. It isn't RGBA yet, which would take
/// more than twice as much memory.
pub struct Small {
    pub frame: frame::Video,
    pub at: Ticks,
    pub number: u64,
}

impl Small {
    fn bytes(&self) -> usize {
        (0..self.frame.planes()).map(|plane| self.frame.data(plane).len()).sum()
    }
}

/// Decoded frames in the order of time. When there are too many, those farthest
/// from the playhead go.
struct Cache {
    frames: BTreeMap<(SegmentId, usize), Small>,
    bytes: usize,
    budget: usize,
    /// Where the playhead is.
    center: Ticks,
}

impl Cache {
    fn new(budget: usize) -> Self {
        Self { frames: BTreeMap::new(), bytes: 0, budget, center: Ticks(0) }
    }

    fn insert(&mut self, segment: SegmentId, frame: usize, small: Small) {
        self.bytes += small.bytes();
        if let Some(replaced) = self.frames.insert((segment, frame), small) {
            self.bytes -= replaced.bytes();
        }
        while self.bytes > self.budget {
            let distance =
                |small: Option<&Small>| small.map_or(0, |small| (small.at - self.center).0.abs());
            let first = distance(self.frames.values().next());
            let last = distance(self.frames.values().next_back());
            let farthest =
                if first > last { self.frames.pop_first() } else { self.frames.pop_last() };
            let Some((_, removed)) = farthest else { return };
            self.bytes -= removed.bytes();
        }
    }
}

#[cfg(test)]
mod tests {
    use ffmpeg_next::format::Pixel;
    use rewind_core::index::{FrameEntry, SegmentIndex};

    use super::*;

    fn small(second: i64) -> Small {
        let frame = frame::Video::new(Pixel::GRAY8, 64, 64);
        Small { frame, at: Ticks::from_seconds(second), number: second as u64 }
    }

    #[test]
    fn a_full_cache_drops_what_is_farthest_from_the_playhead() {
        let size = small(0).bytes();
        let mut cache = Cache::new(size * 3);
        cache.center = Ticks::from_seconds(4);
        for second in 0..8 {
            cache.insert(0, second, small(second as i64));
        }
        let kept: Vec<_> = cache.frames.keys().map(|(_, frame)| *frame).collect();
        assert_eq!(kept, [3, 4, 5]);
        cache.insert(0, 4, small(4));
        assert_eq!(cache.bytes, size * 3);
    }

    #[test]
    fn prepares_the_neighbours_only_near_the_edges_of_a_group() {
        let segment = |id: u64| {
            let start = Ticks::from_seconds(id as i64 * 60);
            let entry = |n: usize| FrameEntry {
                at: start + Ticks::from_seconds(n as i64),
                number: id * 60 + n as u64,
                keyframe: n.is_multiple_of(30),
                repeat: false,
            };
            let frames = (0..60).map(entry).collect();
            let end = start + Ticks::from_seconds(60);
            Arc::new(Segment {
                id,
                index: SegmentIndex { start, end, frames, audio: None },
                bytes: 0,
            })
        };
        let segments = [segment(0), segment(1)];
        let near = |segment, frame| groups_near(&segments, Place { segment, frame });
        assert_eq!(near(0, 15), [(0, 0..30)]);
        assert_eq!(near(0, 5), [(0, 0..30)]);
        assert_eq!(near(0, 25), [(0, 0..30), (0, 30..60)]);
        assert_eq!(near(0, 35), [(0, 30..60), (0, 0..30)]);
        assert_eq!(near(0, 59), [(0, 30..60), (1, 0..30)]);
        assert_eq!(near(1, 0), [(1, 0..30), (0, 30..60)]);
        assert_eq!(near(1, 59), [(1, 30..60)]);
    }
}
