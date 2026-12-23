use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicPtr, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use code_patch::{Error, Patch, Result, Start, replace_start, run_while_none_is_at};
use windows::Win32::System::Memory::{
    PAGE_EXECUTE_READWRITE, PAGE_PROTECTION_FLAGS, PAGE_READWRITE, VirtualProtect,
};

const LONG_JUMP: usize = 14;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Jump,
    LongJump,
    Table,
    Follow,
    JumpAgain,
    TableAgain,
    Overwrite,
}

impl Style {
    pub fn from_number(number: u32) -> Option<Self> {
        let all = [
            Self::Jump,
            Self::LongJump,
            Self::Table,
            Self::Follow,
            Self::JumpAgain,
            Self::TableAgain,
            Self::Overwrite,
        ];
        all.get(number as usize).copied()
    }
}

pub struct Hook {
    index: usize,
    next: AtomicPtr<c_void>,
    placed: Mutex<Option<Placed>>,
}

struct Placed {
    style: Style,
    ours: usize,
    how: How,
}

enum How {
    Jump { patch: Patch, bytes: u64 },
    LongJump { target: usize, before: [u8; LONG_JUMP], after: [u8; LONG_JUMP] },
    Table { place: usize },
}

impl Hook {
    pub const fn new(index: usize) -> Self {
        Self { index, next: AtomicPtr::new(null_mut()), placed: Mutex::new(None) }
    }

    pub fn next(&self) -> *mut c_void {
        self.next.load(Ordering::Acquire)
    }

    pub unsafe fn start(&self, style: Style, object: *mut c_void, ours: *mut c_void) -> Result<()> {
        // SAFETY: the caller's live object has a table with this entry.
        let place = unsafe { (*object.cast::<*mut *mut c_void>()).add(self.index) };
        let mut placed = self.lock();
        // SAFETY: the entry leads to a function with the signature of ours.
        let how = unsafe {
            match style {
                Style::Table | Style::TableAgain => self.take_entry(place, ours)?,
                Style::LongJump => self.jump_far(*place, ours)?,
                _ => self.jump(*place, ours)?,
            }
        };
        *placed = Some(Placed { style, ours: ours as usize, how });
        Ok(())
    }

    pub unsafe fn follow(&self, object: *mut c_void, ours: *mut c_void) {
        // SAFETY: the caller's live object has a table with this entry.
        let function = unsafe { *(*object.cast::<*mut *mut c_void>()).add(self.index) };
        let mut placed = self.lock();
        if let Some(Placed { how: How::Jump { patch, .. }, .. }) = &*placed
            && patch.target() == function
        {
            return;
        }
        // SAFETY: the entry leads to a function with the signature of ours.
        match unsafe { self.jump(function, ours) } {
            Ok(how) => *placed = Some(Placed { style: Style::Follow, ours: ours as usize, how }),
            Err(error) => println!("overlay_error={error:?}"),
        }
    }

    pub fn check(&self) {
        let mut placed = self.lock();
        let Some(Placed { style, ours, how }) = &mut *placed else { return };
        let ours = *ours as *mut c_void;
        // SAFETY: the functions stay loaded and have the signature of ours.
        unsafe {
            match (*style, &mut *how) {
                (Style::JumpAgain, How::Jump { patch, .. }) if patch.start() != Start::Ours => {
                    if let Ok(again) = self.jump(patch.target(), ours) {
                        *how = again;
                    }
                }
                (Style::Overwrite, How::Jump { patch, bytes }) if patch.start() != Start::Ours => {
                    let now = *patch.target().cast::<u64>();
                    let _tried_again = replace_start(patch.target(), now, *bytes, &[]);
                }
                (Style::TableAgain, How::Table { place }) => {
                    let place = *place as *mut *mut c_void;
                    if *place != ours {
                        let _tried_again = self.take_entry(place, ours);
                    }
                }
                _ => {}
            }
        }
    }

    pub fn stop(&self) {
        let Some(Placed { ours, how, .. }) = self.lock().take() else { return };
        // SAFETY: what was there before is still loaded.
        unsafe {
            match how {
                How::Jump { patch, .. } => {
                    let _others_stay = patch.undo();
                }
                How::LongJump { target, before, after } => {
                    if *(target as *const [u8; LONG_JUMP]) == after {
                        let _others_stay = write_far(target, before);
                    }
                }
                How::Table { place } => {
                    let place = place as *mut *mut c_void;
                    if *place == ours as *mut c_void {
                        let _others_stay = write_entry(place, self.next());
                    }
                }
            }
        }
    }

    unsafe fn jump(&self, target: *mut c_void, ours: *mut c_void) -> Result<How> {
        // SAFETY: the caller vouches for both functions.
        unsafe {
            let patch = Patch::prepare(target, ours)?;
            self.next.store(patch.next(), Ordering::Release);
            patch.apply()?;
            Ok(How::Jump { patch, bytes: *target.cast::<u64>() })
        }
    }

    unsafe fn jump_far(&self, target: *mut c_void, ours: *mut c_void) -> Result<How> {
        // SAFETY: the caller vouches for both functions.
        unsafe {
            let patch = Patch::prepare(target, ours)?;
            self.next.store(patch.next(), Ordering::Release);
            let before = *target.cast::<[u8; LONG_JUMP]>();
            let mut after = [0; LONG_JUMP];
            after[..2].copy_from_slice(&[0xFF, 0x25]);
            after[6..].copy_from_slice(&(ours as u64).to_le_bytes());
            write_far(target as usize, after)?;
            Ok(How::LongJump { target: target as usize, before, after })
        }
    }

    unsafe fn take_entry(&self, place: *mut *mut c_void, ours: *mut c_void) -> Result<How> {
        // SAFETY: the caller vouches for the entry and the function.
        unsafe {
            self.next.store(*place, Ordering::Release);
            write_entry(place, ours)?;
        }
        Ok(How::Table { place: place as usize })
    }

    fn lock(&self) -> MutexGuard<'_, Option<Placed>> {
        self.placed.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

unsafe fn write_far(target: usize, code: [u8; LONG_JUMP]) -> Result<()> {
    let inside: Vec<_> = (target + 1..target + LONG_JUMP).collect();
    let place = target as *mut [u8; LONG_JUMP];
    let mut before = PAGE_PROTECTION_FLAGS(0);
    let mut ignored = before;
    // SAFETY: every other thread waits outside these bytes while they change.
    unsafe {
        VirtualProtect(place.cast(), LONG_JUMP, PAGE_EXECUTE_READWRITE, &mut before)?;
        let written = run_while_none_is_at(&inside, || place.write_unaligned(code));
        VirtualProtect(place.cast(), LONG_JUMP, before, &mut ignored)?;
        written
    }
}

unsafe fn write_entry(place: *mut *mut c_void, function: *mut c_void) -> Result<()> {
    let mut before = PAGE_PROTECTION_FLAGS(0);
    let mut ignored = before;
    let size = size_of::<*mut c_void>();
    // SAFETY: only the protection of this entry changes, and it's put back.
    unsafe {
        VirtualProtect(place.cast(), size, PAGE_READWRITE, &mut before)?;
        AtomicPtr::from_ptr(place).store(function, Ordering::Release);
        VirtualProtect(place.cast(), size, before, &mut ignored).map_err(Error::from)
    }
}
