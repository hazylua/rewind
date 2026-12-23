use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering};

use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::Diagnostics::Debug::FlushInstructionCache;
use windows::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_PIN, GetModuleHandleExW,
};
use windows::Win32::System::Memory::{
    PAGE_EXECUTE_READWRITE, PAGE_PROTECTION_FLAGS, VirtualProtect,
};
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::core::PCWSTR;

use crate::copy::{Source, absolute_jump, copy, near_jump, starts_within};
use crate::decode::{Kind, decode};
use crate::image::Image;
use crate::near::Page;
use crate::threads::run_while_none_is_at;
use crate::{Error, Result};

const NEAR_JUMP: usize = 5;
const LONGEST_JUMP: usize = 16;
const COMPARED: usize = 32;
const READ: usize = 48;

const MOST_JUMPS: usize = 4;

const RELAY_AT: usize = 0;
const NEXT_AT: usize = 0x100;
const CLEAN_AT: usize = 0x200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Start {
    Ours,
    AsInFile,
    Foreign,
}

#[derive(Debug)]
pub struct Patch {
    target: usize,
    next: usize,
    clean: usize,
    stored: u64,
    before: u64,
    after: u64,
    starts: Vec<usize>,
}

impl Patch {
    /// Prepares to send the calls of `target` to `ours`, and changes nothing yet.
    ///
    /// # Safety
    /// `target` must be the first instruction of a function in a loaded file.
    pub unsafe fn prepare(target: *mut c_void, ours: *const c_void) -> Result<Self> {
        let image = Image::around(target)?;
        let target = target as usize;
        if !target.is_multiple_of(align_of::<AtomicU64>()) {
            return Err(Error::Misplaced);
        }
        let stored = image.stored(target, READ).ok_or(Error::UnknownCode)?;
        // SAFETY: the function is in a section that holds this many bytes.
        let loaded = unsafe { std::slice::from_raw_parts(target as *const u8, READ) }.to_vec();
        let changed = (0..COMPARED).rev().find(|at| stored[*at] != loaded[*at]);
        let changed = changed.map_or(0, |last| last + 1);

        let mut page = Page::open(target)?;
        let relay = page.address() + RELAY_AT;
        page.write(RELAY_AT, &absolute_jump(ours as usize))?;

        let next = page.address() + NEXT_AT;
        let source = Source { code: &loaded, at: target, may_hold_addresses: changed > 0 };
        let least = if changed > 0 { NEAR_JUMP } else { LONGEST_JUMP };
        // SAFETY: the other program's own jump reads its target from there.
        let read = |place: usize| unsafe { (place as *const usize).read_unaligned() };
        if changed > 0 {
            keep_loaded(target);
        }
        page.write(NEXT_AT, &copy(&source, least, next, read)?)?;

        let clean = page.address() + CLEAN_AT;
        let source = Source { code: stored, at: target, may_hold_addresses: false };
        page.write(CLEAN_AT, &copy(&source, changed.max(LONGEST_JUMP), clean, read)?)?;
        page.keep_as_code()?;

        let before = first_eight(&loaded)?;
        let mut after = before.to_le_bytes();
        after[..NEAR_JUMP].copy_from_slice(&near_jump(target, relay)?);
        let starts = starts_within(&loaded, NEAR_JUMP)?;
        Ok(Self {
            target,
            next,
            clean,
            stored: first_eight(stored)?,
            before,
            after: u64::from_le_bytes(after),
            starts: starts.into_iter().map(|start| target + start).collect(),
        })
    }

    pub fn target(&self) -> *mut c_void {
        self.target as *mut c_void
    }

    /// Goes on as before the patch, through what other programs had put there.
    pub fn next(&self) -> *mut c_void {
        self.next as *mut c_void
    }

    /// Runs the function as its file has it, whatever anyone has put at its start.
    pub fn clean(&self) -> *mut c_void {
        self.clean as *mut c_void
    }

    pub fn start(&self) -> Start {
        // SAFETY: the function stays loaded, and `prepare` checked how it's aligned.
        let now = unsafe { AtomicU64::from_ptr(self.target as *mut u64) }.load(Ordering::Acquire);
        let is_same =
            |other: u64| now.to_le_bytes()[..NEAR_JUMP] == other.to_le_bytes()[..NEAR_JUMP];
        if is_same(self.after) {
            Start::Ours
        } else if is_same(self.stored) {
            Start::AsInFile
        } else {
            Start::Foreign
        }
    }

    /// Puts the jump in place.
    ///
    /// # Safety
    /// The function that `prepare` got as `ours` must have the signature of the target.
    pub unsafe fn apply(&self) -> Result<()> {
        // SAFETY: the new start leads to a function with the same signature.
        unsafe { replace_start(self.target(), self.before, self.after, &self.starts) }
    }

    /// Takes the jump out again, unless another program has put its own over it.
    ///
    /// # Safety
    /// What `next` leads to must still be loaded.
    pub unsafe fn undo(&self) -> Result<()> {
        // SAFETY: the old start is a whole one, and no thread waits inside a jump.
        unsafe { replace_start(self.target(), self.after, self.before, &[]) }
    }
}

/// Replaces the first eight bytes of a function at once, if they're still the expected.
///
/// # Safety
/// The new bytes must be valid code for the function, `target` must be aligned to eight,
/// and `starts` must name each instruction after the first that a thread could be at.
pub unsafe fn replace_start(
    target: *mut c_void,
    expected: u64,
    new: u64,
    starts: &[usize],
) -> Result<()> {
    let mut before = PAGE_PROTECTION_FLAGS(0);
    let mut ignored = before;
    let size = size_of::<u64>();
    // SAFETY: only the protection of the function's start changes, and it's put back. The
    // caller vouches for the bytes, which change at once.
    unsafe {
        VirtualProtect(target, size, PAGE_EXECUTE_READWRITE, &mut before)?;
        let start = AtomicU64::from_ptr(target.cast());
        let replaced = run_while_none_is_at(starts, || {
            start.compare_exchange(expected, new, Ordering::AcqRel, Ordering::Acquire).is_ok()
        });
        VirtualProtect(target, size, before, &mut ignored)?;
        FlushInstructionCache(GetCurrentProcess(), Some(target), size)?;
        if replaced? { Ok(()) } else { Err(Error::Changed) }
    }
}

fn first_eight(code: &[u8]) -> Result<u64> {
    let bytes = code.get(..8).and_then(|bytes| bytes.try_into().ok());
    bytes.map(u64::from_le_bytes).ok_or(Error::UnknownCode)
}

fn keep_loaded(start: usize) {
    let mut at = start;
    for _ in 0..MOST_JUMPS {
        // SAFETY: a function starts here or a jump of the running program leads here.
        let code = unsafe { std::slice::from_raw_parts(at as *const u8, LONGEST_JUMP) };
        let Some(instruction) = decode(code) else { break };
        let after = at + instruction.length;
        at = match instruction.kind {
            Kind::Jump { by } => after.wrapping_add_signed(by as isize),
            // SAFETY: the jump itself reads its target from there.
            Kind::JumpThrough { by } => unsafe {
                (after.wrapping_add_signed(by as isize) as *const usize).read_unaligned()
            },
            _ => break,
        };
    }
    let flags = GET_MODULE_HANDLE_EX_FLAG_PIN | GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS;
    let mut module = HMODULE::default();
    // SAFETY: any address may be passed, and the pointer refers to a live local.
    let _is_no_file = unsafe { GetModuleHandleExW(flags, PCWSTR(at as *const _), &mut module) };
}
