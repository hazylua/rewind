//! Which segments the buffer keeps. This only decides; the buffer thread deletes
//! the files and reports back.

use std::collections::{BTreeMap, VecDeque};

use crate::index::{FrameEntry, SegmentIndex};
use crate::time::Ticks;

pub type SegmentId = u64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Segment {
    /// Goes up by one per segment, so it's also the order.
    pub id: SegmentId,
    pub index: SegmentIndex,
    pub bytes: u64,
}

/// Keeps segments from being evicted by age while it's held. Give it back with
/// `Ring::release`.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Lease(u64);

/// Files to delete. They count towards the disk cap until `Ring::deleted`.
#[derive(Debug, Default, PartialEq, Eq)]
#[must_use]
pub struct Evicted {
    pub segments: Vec<SegmentId>,
    /// The disk cap was reached and took segments someone holds a lease on.
    pub took_pinned: bool,
}

#[derive(Debug)]
pub struct Ring {
    length: Ticks,
    max_bytes: u64,
    /// Oldest first.
    segments: VecDeque<Segment>,
    leases: BTreeMap<u64, Vec<SegmentId>>,
    next_lease: u64,
    deleting: BTreeMap<SegmentId, Deleting>,
}

#[derive(Debug)]
struct Deleting {
    bytes: u64,
    /// Deleting failed, most likely because the file is still open.
    stuck: bool,
}

impl Ring {
    pub fn new(length: Ticks, max_bytes: u64) -> Self {
        Self {
            length,
            max_bytes,
            segments: VecDeque::new(),
            leases: BTreeMap::new(),
            next_lease: 0,
            deleting: BTreeMap::new(),
        }
    }

    pub fn segments(&self) -> impl DoubleEndedIterator<Item = &Segment> {
        self.segments.iter()
    }

    /// How much is recorded. Pauses don't count.
    pub fn recorded(&self) -> Ticks {
        self.segments.iter().fold(Ticks(0), |sum, segment| sum + segment.index.duration())
    }

    /// Everything on disk, including files that are yet to be deleted.
    pub fn bytes_on_disk(&self) -> u64 {
        self.kept_bytes() + self.deleting.values().map(|file| file.bytes).sum::<u64>()
    }

    pub fn push(&mut self, segment: Segment) -> Evicted {
        self.segments.push_back(segment);
        self.evict()
    }

    pub fn set_length(&mut self, length: Ticks) -> Evicted {
        self.length = length;
        self.evict()
    }

    pub fn set_max_bytes(&mut self, max_bytes: u64) -> Evicted {
        self.max_bytes = max_bytes;
        self.evict()
    }

    /// Holds on to every segment that overlaps `from..to`.
    pub fn lease(&mut self, from: Ticks, to: Ticks) -> Lease {
        let covered = self
            .segments
            .iter()
            .filter(|segment| segment.index.start < to && segment.index.end > from)
            .map(|segment| segment.id)
            .collect();
        let id = self.next_lease;
        self.next_lease += 1;
        self.leases.insert(id, covered);
        Lease(id)
    }

    /// Gives a lease back. What it kept past the buffer's length goes at once.
    pub fn release(&mut self, lease: Lease) -> Evicted {
        self.leases.remove(&lease.0);
        self.evict()
    }

    /// The file is gone.
    pub fn deleted(&mut self, id: SegmentId) {
        self.deleting.remove(&id);
    }

    /// The file can't be deleted yet. The space it takes has to come from
    /// elsewhere until then.
    pub fn delete_failed(&mut self, id: SegmentId) -> Evicted {
        if let Some(file) = self.deleting.get_mut(&id) {
            file.stuck = true;
        }
        self.evict()
    }

    /// The picture on screen at `time`.
    pub fn frame_at(&self, time: Ticks) -> Option<&FrameEntry> {
        self.segments.iter().rev().find_map(|segment| segment.index.frame_at(time))
    }

    pub fn frame_numbered(&self, number: u64) -> Option<&FrameEntry> {
        self.segments.iter().find_map(|segment| segment.index.frame_numbered(number))
    }

    fn kept_bytes(&self) -> u64 {
        self.segments.iter().map(|segment| segment.bytes).sum()
    }

    fn is_pinned(&self, id: SegmentId) -> bool {
        self.leases.values().any(|covered| covered.contains(&id))
    }

    fn evict(&mut self) -> Evicted {
        let mut evicted = Evicted::default();
        for id in self.expired() {
            self.remove(id, &mut evicted);
        }
        loop {
            let stuck: u64 = self.deleting.values().filter(|f| f.stuck).map(|f| f.bytes).sum();
            // The newest segment stays, or a cap that is too small would leave
            // nothing at all.
            if self.kept_bytes() + stuck <= self.max_bytes || self.segments.len() <= 1 {
                return evicted;
            }
            let older = self.segments.iter().take(self.segments.len() - 1).map(|s| s.id);
            let unpinned = older.clone().find(|id| !self.is_pinned(*id));
            let Some(id) = unpinned.or(older.clone().next()) else { return evicted };
            evicted.took_pinned |= unpinned.is_none();
            self.remove(id, &mut evicted);
        }
    }

    /// Unpinned segments the buffer is full without.
    fn expired(&self) -> Vec<SegmentId> {
        let mut newer = Ticks(0);
        let mut expired = Vec::new();
        for segment in self.segments.iter().rev() {
            if newer >= self.length && !self.is_pinned(segment.id) {
                expired.push(segment.id);
            }
            newer = newer + segment.index.duration();
        }
        expired.reverse();
        expired
    }

    fn remove(&mut self, id: SegmentId, evicted: &mut Evicted) {
        let Some(position) = self.segments.iter().position(|segment| segment.id == id) else {
            return;
        };
        if let Some(segment) = self.segments.remove(position) {
            self.deleting.insert(id, Deleting { bytes: segment.bytes, stuck: false });
            evicted.segments.push(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NO_CAP: u64 = u64::MAX;

    /// A segment of two seconds and 100 bytes with one frame.
    fn segment(id: SegmentId, start_seconds: i64) -> Segment {
        let start = Ticks::from_seconds(start_seconds);
        let frame = FrameEntry { at: start, number: id, keyframe: true, repeat: false };
        let end = start + Ticks::from_seconds(2);
        Segment {
            id,
            index: SegmentIndex { start, end, frames: vec![frame], audio: None },
            bytes: 100,
        }
    }

    /// Segments `0..count`, one after the other. Returns what was evicted.
    fn fill(ring: &mut Ring, count: u64) -> Vec<SegmentId> {
        (0..count).flat_map(|id| ring.push(segment(id, id as i64 * 2)).segments).collect()
    }

    fn kept(ring: &Ring) -> Vec<SegmentId> {
        ring.segments().map(|segment| segment.id).collect()
    }

    fn ring(seconds: i64, max_bytes: u64) -> Ring {
        Ring::new(Ticks::from_seconds(seconds), max_bytes)
    }

    #[test]
    fn keeps_at_least_the_configured_length() {
        let mut ring = ring(5, NO_CAP);
        assert_eq!(fill(&mut ring, 6), [0, 1, 2]);
        assert_eq!(kept(&ring), [3, 4, 5]);
        assert_eq!(ring.recorded(), Ticks::from_seconds(6));
    }

    #[test]
    fn a_pause_does_not_empty_the_buffer() {
        let mut ring = ring(10, NO_CAP);
        fill(&mut ring, 3);
        assert_eq!(ring.push(segment(3, 9000)), Evicted::default());
        assert_eq!(kept(&ring), [0, 1, 2, 3]);
    }

    #[test]
    fn a_shorter_length_applies_at_once() {
        let mut ring = ring(100, NO_CAP);
        fill(&mut ring, 5);
        assert_eq!(ring.set_length(Ticks::from_seconds(4)).segments, [0, 1, 2]);
    }

    #[test]
    fn a_leased_segment_outlives_the_buffer_length() {
        let mut ring = ring(4, NO_CAP);
        fill(&mut ring, 2);
        let lease = ring.lease(Ticks::from_seconds(1), Ticks::from_seconds(2));
        let evicted: Vec<_> =
            (2..6).flat_map(|id| ring.push(segment(id, id as i64 * 2)).segments).collect();
        assert_eq!(evicted, [1, 2, 3]);
        assert_eq!(kept(&ring), [0, 4, 5]);
        assert_eq!(ring.release(lease).segments, [0]);
    }

    #[test]
    fn a_segment_stays_until_its_last_lease_ends() {
        let mut ring = ring(2, NO_CAP);
        fill(&mut ring, 1);
        let first = ring.lease(Ticks(0), Ticks::from_seconds(1));
        let second = ring.lease(Ticks(0), Ticks::from_seconds(1));
        assert_eq!(ring.push(segment(1, 2)), Evicted::default());
        assert_eq!(ring.release(first), Evicted::default());
        assert_eq!(ring.release(second).segments, [0]);
    }

    #[test]
    fn the_disk_cap_takes_the_oldest_unpinned_segment_first() {
        let mut ring = ring(100, 300);
        fill(&mut ring, 3);
        let _lease = ring.lease(Ticks(0), Ticks::from_seconds(2));
        let evicted = ring.push(segment(3, 6));
        assert_eq!(evicted, Evicted { segments: vec![1], took_pinned: false });
        assert_eq!(kept(&ring), [0, 2, 3]);
    }

    #[test]
    fn the_disk_cap_takes_pinned_segments_when_nothing_else_is_left() {
        let mut ring = ring(100, 300);
        fill(&mut ring, 3);
        let _lease = ring.lease(Ticks(0), Ticks::from_seconds(100));
        let evicted = ring.push(segment(3, 6));
        assert_eq!(evicted, Evicted { segments: vec![0], took_pinned: true });
    }

    #[test]
    fn the_newest_segment_survives_a_cap_that_is_too_small() {
        let mut ring = ring(100, 10);
        assert_eq!(fill(&mut ring, 3), [0, 1]);
        assert_eq!(kept(&ring), [2]);
    }

    #[test]
    fn files_waiting_to_be_deleted_count_as_disk_space() {
        let mut ring = ring(2, NO_CAP);
        assert_eq!(fill(&mut ring, 2), [0]);
        assert_eq!(ring.bytes_on_disk(), 200);
        ring.deleted(0);
        assert_eq!(ring.bytes_on_disk(), 100);
    }

    #[test]
    fn a_file_that_cannot_be_deleted_makes_room_elsewhere_once() {
        let mut ring = ring(100, 300);
        assert_eq!(fill(&mut ring, 4), [0]);
        assert_eq!(ring.delete_failed(0).segments, [1]);
        ring.deleted(1);
        assert_eq!(ring.delete_failed(0), Evicted::default());
        assert_eq!(ring.bytes_on_disk(), 300);
    }

    #[test]
    fn looks_frames_up_across_segments() {
        let mut ring = ring(100, NO_CAP);
        fill(&mut ring, 3);
        let mut repeated = segment(3, 6);
        repeated.index.frames[0] =
            FrameEntry { number: 2, repeat: true, ..repeated.index.frames[0] };
        let _ = ring.push(repeated);
        let number = |seconds| ring.frame_at(Ticks::from_seconds(seconds)).map(|f| f.number);
        assert_eq!(number(-1), None);
        assert_eq!(number(3), Some(1));
        // On screen at 7 s is still the picture from 4 s.
        assert_eq!(number(7), Some(2));
        assert_eq!(ring.frame_numbered(2).map(|f| f.at), Some(Ticks::from_seconds(4)));
    }
}
