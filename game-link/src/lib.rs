use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

pub const LAYOUT: u32 = 3;
pub const SLOTS: usize = 8;
const DETAIL_PARTS: usize = 32;
const PART: usize = size_of::<u64>();
pub const START_MESSAGE: &str = "rewind-game-capture-start";
pub const HOOK_PROCEDURE: &str = "rewind_receive_message";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Stage {
    Requested,
    Loaded,
    Hooked,
    Presenting,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Refusal {
    OtherVersion = 1,
    OtherAdapter,
    HighDynamicRange,
    PixelFormat,
    Direct3D,
    Crashed,
    OtherProgram,
}

impl Refusal {
    const ALL: [Self; 7] = [
        Self::OtherVersion,
        Self::OtherAdapter,
        Self::HighDynamicRange,
        Self::PixelFormat,
        Self::Direct3D,
        Self::Crashed,
        Self::OtherProgram,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Obstacle {
    OtherWindow = 1,
    NoQueue,
}

impl Obstacle {
    const ALL: [Self; 2] = [Self::OtherWindow, Self::NoQueue];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    pub presented_at: u64,
    pub fence: u64,
    pub fence_value: u64,
    pub texture: u64,
    pub hook_ticks: u64,
}

#[derive(Debug, Default)]
#[repr(C)]
struct Slot {
    presented_at: AtomicU64,
    fence: AtomicU64,
    fence_value: AtomicU64,
    texture: AtomicU64,
    hook_ticks: AtomicU64,
}

#[derive(Debug, Default)]
#[repr(C)]
pub struct Shared {
    layout: AtomicU32,
    owner: AtomicU32,
    window: AtomicU64,
    adapter: AtomicU64,
    stage: AtomicU32,
    refusal: AtomicU32,
    ended: AtomicU32,
    recording: AtomicU32,
    size: AtomicU64,
    lost: AtomicU64,
    written: AtomicU64,
    read: AtomicU64,
    presents: AtomicU64,
    obstacle: AtomicU32,
    detail: [AtomicU64; DETAIL_PARTS],
    slots: [Slot; SLOTS],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
    pub owner: u32,
    pub window: u64,
    pub adapter: u64,
}

impl Shared {
    pub fn request(&self, request: Request) {
        self.owner.store(request.owner, Ordering::Relaxed);
        self.window.store(request.window, Ordering::Relaxed);
        self.adapter.store(request.adapter, Ordering::Relaxed);
        self.layout.store(LAYOUT, Ordering::Release);
    }

    pub fn requested(&self) -> Option<Request> {
        (self.layout.load(Ordering::Acquire) == LAYOUT).then(|| Request {
            owner: self.owner.load(Ordering::Relaxed),
            window: self.window.load(Ordering::Relaxed),
            adapter: self.adapter.load(Ordering::Relaxed),
        })
    }

    pub fn reach(&self, stage: Stage) {
        self.stage.fetch_max(stage as u32, Ordering::Release);
    }

    pub fn has_reached(&self, stage: Stage) -> bool {
        self.stage.load(Ordering::Acquire) >= stage as u32
    }

    pub fn refuse(&self, refusal: Refusal) {
        let _first_stays =
            self.refusal.compare_exchange(0, refusal as u32, Ordering::Release, Ordering::Relaxed);
    }

    pub fn refusal(&self) -> Option<Refusal> {
        let number = self.refusal.load(Ordering::Acquire);
        Refusal::ALL.into_iter().find(|refusal| *refusal as u32 == number)
    }

    pub fn explain(&self, detail: &str) {
        for (part, bytes) in self.detail.iter().zip(detail.as_bytes().chunks(PART)) {
            let mut padded = [0; PART];
            padded[..bytes.len()].copy_from_slice(bytes);
            part.store(u64::from_le_bytes(padded), Ordering::Relaxed);
        }
    }

    pub fn detail(&self) -> String {
        let bytes: Vec<u8> = self
            .detail
            .iter()
            .flat_map(|part| part.load(Ordering::Relaxed).to_le_bytes())
            .take_while(|byte| *byte != 0)
            .collect();
        String::from_utf8_lossy(&bytes).into_owned()
    }

    pub fn meet(&self, obstacle: Obstacle) {
        self.obstacle.store(obstacle as u32, Ordering::Relaxed);
    }

    pub fn obstacle(&self) -> Option<Obstacle> {
        let number = self.obstacle.load(Ordering::Relaxed);
        Obstacle::ALL.into_iter().find(|obstacle| *obstacle as u32 == number)
    }

    pub fn set_presents(&self, presents: u64) {
        self.presents.store(presents, Ordering::Relaxed);
    }

    pub fn presents(&self) -> u64 {
        self.presents.load(Ordering::Relaxed)
    }

    pub fn end(&self) {
        self.ended.store(1, Ordering::Release);
    }

    pub fn has_ended(&self) -> bool {
        self.ended.load(Ordering::Acquire) != 0
    }

    pub fn start_recording(&self) {
        self.recording.store(1, Ordering::Release);
    }

    pub fn is_recording(&self) -> bool {
        self.recording.load(Ordering::Acquire) != 0
    }

    pub fn set_size(&self, width: u32, height: u32) {
        self.size.store(u64::from(width) << 32 | u64::from(height), Ordering::Release);
    }

    pub fn size(&self) -> (u32, u32) {
        let size = self.size.load(Ordering::Acquire);
        ((size >> 32) as u32, size as u32)
    }

    pub fn count_lost(&self, frames: u64) {
        self.lost.fetch_add(frames, Ordering::Relaxed);
    }

    pub fn lost(&self) -> u64 {
        self.lost.load(Ordering::Relaxed)
    }

    pub fn free_slot(&self) -> Option<usize> {
        let written = self.written.load(Ordering::Relaxed);
        let waiting = written.wrapping_sub(self.read.load(Ordering::Acquire));
        (waiting < SLOTS as u64).then_some((written % SLOTS as u64) as usize)
    }

    pub fn publish(&self, frame: Frame) {
        let written = self.written.load(Ordering::Relaxed);
        let slot = &self.slots[(written % SLOTS as u64) as usize];
        slot.presented_at.store(frame.presented_at, Ordering::Relaxed);
        slot.fence.store(frame.fence, Ordering::Relaxed);
        slot.fence_value.store(frame.fence_value, Ordering::Relaxed);
        slot.texture.store(frame.texture, Ordering::Relaxed);
        slot.hook_ticks.store(frame.hook_ticks, Ordering::Relaxed);
        self.written.store(written.wrapping_add(1), Ordering::Release);
    }

    pub fn next_frame(&self) -> Option<(usize, Frame)> {
        let read = self.read.load(Ordering::Relaxed);
        if read == self.written.load(Ordering::Acquire) {
            return None;
        }
        let index = (read % SLOTS as u64) as usize;
        let slot = &self.slots[index];
        let frame = Frame {
            presented_at: slot.presented_at.load(Ordering::Relaxed),
            fence: slot.fence.load(Ordering::Relaxed),
            fence_value: slot.fence_value.load(Ordering::Relaxed),
            texture: slot.texture.load(Ordering::Relaxed),
            hook_ticks: slot.hook_ticks.load(Ordering::Relaxed),
        };
        Some((index, frame))
    }

    pub fn release_frame(&self) {
        self.read.fetch_add(1, Ordering::Release);
    }
}

pub fn memory_name(process: u32, session: u32) -> String {
    name(process, session, "memory")
}

pub fn event_name(process: u32, session: u32) -> String {
    name(process, session, "event")
}

pub fn texture_name(process: u32, session: u32, number: u64) -> String {
    name(process, session, &format!("texture-{number}"))
}

pub fn fence_name(process: u32, session: u32, number: u64) -> String {
    name(process, session, &format!("fence-{number}"))
}

fn name(process: u32, session: u32, what: &str) -> String {
    format!(r"Local\rewind-game-{process}-{session}-{what}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(number: u64) -> Frame {
        Frame { presented_at: number, fence: 1, fence_value: number, texture: 2, hook_ticks: 3 }
    }

    #[test]
    fn frames_come_out_once_and_in_order() {
        let shared = Shared::default();
        assert_eq!(shared.next_frame(), None);
        for number in 0..30 {
            shared.publish(frame(number));
            assert_eq!(shared.next_frame(), Some((number as usize % SLOTS, frame(number))));
            shared.release_frame();
            assert_eq!(shared.next_frame(), None);
        }
    }

    #[test]
    fn a_full_ring_has_no_free_slot_until_a_frame_is_released() {
        let shared = Shared::default();
        for number in 0..SLOTS {
            assert_eq!(shared.free_slot(), Some(number));
            shared.publish(frame(number as u64));
        }
        assert_eq!(shared.free_slot(), None);
        assert_eq!(shared.next_frame(), Some((0, frame(0))));
        assert_eq!(shared.free_slot(), None);
        shared.release_frame();
        assert_eq!(shared.free_slot(), Some(0));
    }

    #[test]
    fn a_reader_that_counts_too_far_leaves_no_free_slot() {
        let shared = Shared::default();
        shared.release_frame();
        assert_eq!(shared.free_slot(), None);
    }

    #[test]
    fn stages_only_go_forward_and_the_first_refusal_stays() {
        let shared = Shared::default();
        shared.reach(Stage::Hooked);
        shared.reach(Stage::Loaded);
        assert!(shared.has_reached(Stage::Hooked));
        assert!(!shared.has_reached(Stage::Presenting));
        assert_eq!(shared.refusal(), None);
        shared.refuse(Refusal::PixelFormat);
        shared.refuse(Refusal::Crashed);
        assert_eq!(shared.refusal(), Some(Refusal::PixelFormat));
    }

    #[test]
    fn the_detail_comes_out_whole_or_cut_off_at_the_end() {
        let shared = Shared::default();
        assert_eq!(shared.detail(), "");
        shared.explain("Patch(TooFar)");
        assert_eq!(shared.detail(), "Patch(TooFar)");
        let longest = DETAIL_PARTS * PART;
        shared.explain(&"x".repeat(longest + 1));
        assert_eq!(shared.detail(), "x".repeat(longest));
    }

    #[test]
    fn the_last_obstacle_is_the_one_that_counts() {
        let shared = Shared::default();
        assert_eq!(shared.obstacle(), None);
        shared.meet(Obstacle::OtherWindow);
        shared.meet(Obstacle::NoQueue);
        assert_eq!(shared.obstacle(), Some(Obstacle::NoQueue));
    }

    #[test]
    fn another_layout_is_no_request() {
        let shared = Shared::default();
        assert_eq!(shared.requested(), None);
        let request = Request { owner: 7, window: 8, adapter: 9 };
        shared.request(request);
        assert_eq!(shared.requested(), Some(request));
        shared.layout.store(LAYOUT + 1, Ordering::Relaxed);
        assert_eq!(shared.requested(), None);
    }

    #[test]
    fn keeps_both_sides_of_the_size() {
        let shared = Shared::default();
        shared.set_size(3840, 2160);
        assert_eq!(shared.size(), (3840, 2160));
    }

    #[test]
    fn names_differ_between_processes_sessions_and_objects() {
        let names = [
            memory_name(1, 2),
            memory_name(2, 1),
            event_name(1, 2),
            texture_name(1, 2, 3),
            texture_name(1, 2, 4),
            fence_name(1, 2, 3),
        ];
        for (index, name) in names.iter().enumerate() {
            assert!(!names[..index].contains(name), "{name}");
        }
    }
}
