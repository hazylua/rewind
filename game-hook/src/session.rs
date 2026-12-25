use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::{process, thread};

use game_link::{Refusal, Request, Shared, Stage, event_name, memory_name};
use windows::Win32::Foundation::{HANDLE, WAIT_TIMEOUT};
use windows::Win32::System::Memory::{
    FILE_MAP_ALL_ACCESS, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, OpenFileMappingW,
    UnmapViewOfFile,
};
use windows::Win32::System::Threading::{
    EVENT_MODIFY_STATE, OpenEventW, OpenProcess, PROCESS_SYNCHRONIZE, SetEvent, WaitForSingleObject,
};
use windows::core::{Error, HSTRING, Result};

use crate::detour::Installed;
use crate::{detour, direct3d12, guarded, recorder};

const CHECK_MILLISECONDS: u32 = 100;

static CURRENT: Mutex<Option<Arc<Session>>> = Mutex::new(None);
static IS_ACTIVE: AtomicBool = AtomicBool::new(false);
static LAST_STARTED: AtomicU32 = AtomicU32::new(0);

pub struct Session {
    pub id: u32,
    pub request: Request,
    memory: Memory,
    event: OwnedHandle,
    owner: OwnedHandle,
}

impl Session {
    pub fn shared(&self) -> &Shared {
        self.memory.shared()
    }

    pub fn wake_owner(&self) {
        // SAFETY: the event is open.
        let _rewind_looks_anyway = unsafe { SetEvent(HANDLE(self.event.as_raw_handle())) };
    }

    fn open(id: u32) -> Result<Option<Self>> {
        let memory = Memory::open(&memory_name(process::id(), id))?;
        let Some(request) = memory.shared().requested() else {
            memory.shared().refuse(Refusal::OtherVersion);
            return Ok(None);
        };
        // SAFETY: both functions return new handles that nothing else closes.
        let (event, owner) = unsafe {
            let name = HSTRING::from(event_name(process::id(), id));
            let event = OpenEventW(EVENT_MODIFY_STATE, false, &name)?;
            let event = OwnedHandle::from_raw_handle(event.0);
            let owner = OpenProcess(PROCESS_SYNCHRONIZE, false, request.owner)?;
            (event, OwnedHandle::from_raw_handle(owner.0))
        };
        Ok(Some(Self { id, request, memory, event, owner }))
    }

    fn goes_on(&self) -> bool {
        // SAFETY: the process handle is open.
        let waited =
            unsafe { WaitForSingleObject(HANDLE(self.owner.as_raw_handle()), CHECK_MILLISECONDS) };
        waited == WAIT_TIMEOUT && !self.shared().has_ended() && self.shared().refusal().is_none()
    }
}

struct Memory {
    view: MEMORY_MAPPED_VIEW_ADDRESS,
}

// SAFETY: the memory holds nothing but atomics, and any thread may unmap it.
unsafe impl Send for Memory {}
// SAFETY: the memory holds nothing but atomics.
unsafe impl Sync for Memory {}

impl Memory {
    fn open(name: &str) -> Result<Self> {
        // SAFETY: the mapping handle is new and closed once. The view keeps the memory.
        unsafe {
            let mapping = OpenFileMappingW(FILE_MAP_ALL_ACCESS.0, false, &HSTRING::from(name))?;
            let mapping = OwnedHandle::from_raw_handle(mapping.0);
            let mapping = HANDLE(mapping.as_raw_handle());
            let view = MapViewOfFile(mapping, FILE_MAP_ALL_ACCESS, 0, 0, size_of::<Shared>());
            if view.Value.is_null() { Err(Error::from_thread()) } else { Ok(Self { view }) }
        }
    }

    fn shared(&self) -> &Shared {
        // SAFETY: the view is this large, aligned to a page, and stays until the drop.
        unsafe { &*self.view.Value.cast() }
    }
}

impl Drop for Memory {
    fn drop(&mut self) {
        // SAFETY: nothing borrows the view any more.
        let _unmapped = unsafe { UnmapViewOfFile(self.view) };
    }
}

pub fn start(id: u32) {
    if LAST_STARTED.swap(id, Ordering::AcqRel) == id {
        return;
    }
    let run = move || {
        guarded(|| run(id));
    };
    let _rewind_stops_waiting = thread::Builder::new().name("rewind".to_owned()).spawn(run);
}

pub fn is_active() -> bool {
    IS_ACTIVE.load(Ordering::Acquire)
}

pub fn current() -> Option<Arc<Session>> {
    if is_active() { lock().clone() } else { None }
}

pub fn give_up() {
    IS_ACTIVE.store(false, Ordering::Release);
    if let Some(session) = lock().take() {
        session.shared().refuse(Refusal::Crashed);
    }
}

fn run(id: u32) {
    let Ok(Some(session)) = Session::open(id) else { return };
    let session = Arc::new(session);
    session.shared().reach(Stage::Loaded);
    *lock() = Some(Arc::clone(&session));
    IS_ACTIVE.store(true, Ordering::Release);

    let mut installed = Installed::default();
    loop {
        if let Err(error) = installed.install_missing() {
            session.shared().explain(&format!("{error:?}"));
            session.shared().refuse(error.into());
        }
        session.shared().set_presents(detour::presents());
        recorder::let_go_of_lost_device();
        if installed.any() {
            session.shared().reach(Stage::Hooked);
        }
        if !session.goes_on() {
            break;
        }
    }

    let mut current = lock();
    if current.as_ref().is_some_and(|current| current.id == id) {
        IS_ACTIVE.store(false, Ordering::Release);
        *current = None;
        drop(current);
        direct3d12::forget_queues();
        detour::forget_device();
    }
}

fn lock() -> MutexGuard<'static, Option<Arc<Session>>> {
    CURRENT.lock().unwrap_or_else(PoisonError::into_inner)
}
