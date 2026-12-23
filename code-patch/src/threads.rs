use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::process;
use std::thread;
use std::time::Duration;

use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Diagnostics::Debug::{
    CONTEXT, CONTEXT_CONTROL_AMD64, GetThreadContext,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows::Win32::System::Threading::{
    GetCurrentThreadId, OpenThread, ResumeThread, SuspendThread, THREAD_GET_CONTEXT,
    THREAD_SUSPEND_RESUME,
};

use crate::{Error, Result};

const TRIES: u32 = 100;
const PAUSE: Duration = Duration::from_millis(1);

#[repr(C, align(16))]
struct Aligned(CONTEXT);

pub fn run_while_none_is_at<T>(places: &[usize], mut run: impl FnMut() -> T) -> Result<T> {
    if places.is_empty() {
        return Ok(run());
    }
    for _ in 0..TRIES {
        let threads = others()?;
        let paused = Paused::all(&threads);
        let result = paused.is_clear_of(places).then(&mut run);
        drop(paused);
        if let Some(result) = result {
            return Ok(result);
        }
        thread::sleep(PAUSE);
    }
    Err(Error::Busy)
}

struct Paused<'a>(&'a [OwnedHandle]);

impl<'a> Paused<'a> {
    fn all(threads: &'a [OwnedHandle]) -> Self {
        for thread in threads {
            // SAFETY: the handle is open and allows this. It's undone on drop, and nothing
            // allocates until then, since a paused thread can hold the lock of the heap.
            let _has_ended = unsafe { SuspendThread(raw(thread)) };
        }
        Self(threads)
    }

    fn is_clear_of(&self, places: &[usize]) -> bool {
        self.0.iter().all(|thread| {
            let mut context =
                Aligned(CONTEXT { ContextFlags: CONTEXT_CONTROL_AMD64, ..Default::default() });
            // SAFETY: the thread is paused, and the aligned context is live.
            let is_known = unsafe { GetThreadContext(raw(thread), &mut context.0) }.is_ok();
            !is_known || !places.contains(&(context.0.Rip as usize))
        })
    }
}

impl Drop for Paused<'_> {
    fn drop(&mut self) {
        for thread in self.0 {
            // SAFETY: this value paused the thread once.
            unsafe { ResumeThread(raw(thread)) };
        }
    }
}

fn others() -> Result<Vec<OwnedHandle>> {
    let mut entry =
        THREADENTRY32 { dwSize: size_of::<THREADENTRY32>() as u32, ..Default::default() };
    let mut threads = Vec::new();
    // SAFETY: every handle is new and closed once, and the entry is a live local that
    // says how large it is.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0)?;
        let snapshot = OwnedHandle::from_raw_handle(snapshot.0);
        let (own, current) = (process::id(), GetCurrentThreadId());
        let mut found = Thread32First(raw(&snapshot), &mut entry);
        while found.is_ok() {
            if entry.th32OwnerProcessID == own && entry.th32ThreadID != current {
                let access = THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT;
                if let Ok(thread) = OpenThread(access, false, entry.th32ThreadID) {
                    threads.push(OwnedHandle::from_raw_handle(thread.0));
                }
            }
            found = Thread32Next(raw(&snapshot), &mut entry);
        }
    }
    Ok(threads)
}

fn raw(handle: &OwnedHandle) -> HANDLE {
    HANDLE(handle.as_raw_handle())
}
