use std::hash::{DefaultHasher, Hash, Hasher};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use std::{env, fs, io};

use game_link::{
    Frame, HOOK_PROCEDURE, Refusal as HookRefusal, Request, SLOTS, START_MESSAGE, Shared, Stage,
    event_name, fence_name, memory_name, texture_name,
};
use rewind_core::placement::Size;
use windows::Win32::Foundation::{
    HANDLE, HINSTANCE, HWND, INVALID_HANDLE_VALUE, LPARAM, WAIT_OBJECT_0, WPARAM,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_ALL_ACCESS, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile,
    PAGE_READWRITE, UnmapViewOfFile,
};
use windows::Win32::System::Threading::{
    CreateEventW, IsWow64Process, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE, SetEvent, WaitForMultipleObjects,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowThreadProcessId, HHOOK, PostThreadMessageW, RegisterWindowMessageW, SetWindowsHookExW,
    UnhookWindowsHookEx, WH_GETMESSAGE,
};
use windows::core::{BOOL, HSTRING, PCSTR};
use windows_capture::window::Window;

use super::d3d::{self, Gpu, SharedFence, Texture};
use super::wgc::{OnFrame, is_minimised, is_open, now, ticks};
use crate::folders;
use crate::messages::message;

const HOOK_FILE: &str = "rewind_game_hook.dll";
const COPY_PREFIX: &str = "rewind-game-hook-";
const LOADING: Duration = Duration::from_secs(3);
const LOOK: Duration = Duration::from_millis(50);
const WAKE_MILLISECONDS: u32 = 100;

#[derive(Debug, thiserror::Error)]
pub enum Refusal {
    #[error("{}", message!("gameCapture.fileMissing", path = .0.display()))]
    FileMissing(PathBuf),
    #[error("{}", message!("gameCapture.cantCopy", error = .0))]
    Copy(#[from] io::Error),
    #[error("{}", message!("gameCapture.notAllowed"))]
    NotAllowed,
    #[error("{}", message!("gameCapture.is32Bit"))]
    Is32Bit,
    #[error("{}", message!("gameCapture.noFrames"))]
    NoFrames,
    #[error("{}", message!("gameCapture.otherAdapter"))]
    OtherAdapter,
    #[error("{}", message!("gameCapture.highDynamicRange"))]
    HighDynamicRange,
    #[error("{}", message!("gameCapture.pixelFormat"))]
    PixelFormat,
    #[error("{}", message!("gameCapture.otherProgram"))]
    OtherProgram,
    #[error("{}", message!("gameCapture.failedInGame"))]
    FailedInGame,
    #[error(transparent)]
    Direct3D(#[from] d3d::Error),
}

impl From<HookRefusal> for Refusal {
    fn from(refusal: HookRefusal) -> Self {
        match refusal {
            HookRefusal::OtherAdapter => Self::OtherAdapter,
            HookRefusal::HighDynamicRange => Self::HighDynamicRange,
            HookRefusal::PixelFormat => Self::PixelFormat,
            HookRefusal::OtherProgram => Self::OtherProgram,
            HookRefusal::OtherVersion | HookRefusal::Direct3D | HookRefusal::Crashed => {
                Self::FailedInGame
            }
        }
    }
}

impl From<windows::core::Error> for Refusal {
    fn from(error: windows::core::Error) -> Self {
        Self::Direct3D(error.into())
    }
}

pub struct Link {
    memory: Memory,
    event: OwnedHandle,
    game: OwnedHandle,
    process: u32,
    session: u32,
    window: Window,
}

struct Memory {
    _mapping: OwnedHandle,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
}

// SAFETY: the memory holds nothing but atomics, and any thread may unmap it.
unsafe impl Send for Memory {}
// SAFETY: the memory holds nothing but atomics.
unsafe impl Sync for Memory {}

impl Memory {
    fn create(name: &str) -> windows::core::Result<Self> {
        let bytes = size_of::<Shared>();
        // SAFETY: the mapping handle is new and closed once. Windows fills the memory with
        // zeros, which every field allows.
        unsafe {
            let (file, name) = (INVALID_HANDLE_VALUE, HSTRING::from(name));
            let mapping = CreateFileMappingW(file, None, PAGE_READWRITE, 0, bytes as u32, &name)?;
            let _mapping = OwnedHandle::from_raw_handle(mapping.0);
            let view = MapViewOfFile(mapping, FILE_MAP_ALL_ACCESS, 0, 0, bytes);
            if view.Value.is_null() {
                return Err(windows::core::Error::from_thread());
            }
            Ok(Self { _mapping, view })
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

impl Link {
    pub fn load(gpu: &Gpu, window: Window) -> Result<Self, Refusal> {
        let handle = HWND(window.as_raw_hwnd());
        let mut process = 0;
        // SAFETY: the pointer refers to a live local, and any window handle may be passed.
        let thread = unsafe { GetWindowThreadProcessId(handle, Some(&mut process)) };
        let game = open_process(process)?;
        if is_32_bit(&game)? {
            return Err(Refusal::Is32Bit);
        }
        let file = copy_of_hook()?;

        let session = (now().map_or(0, |now| now.0) as u32).max(1);
        let memory = Memory::create(&memory_name(process, session))?;
        let event = create_event(&HSTRING::from(event_name(process, session)))?;
        memory.shared().request(Request {
            owner: std::process::id(),
            window: handle.0 as u64,
            adapter: gpu.luid,
        });
        let link = Self { memory, event, game, process, session, window };
        link.load_into(thread, &file)?;
        tracing::info!(process, session, file = %file.display(), "the game loaded the hook");
        Ok(link)
    }

    fn load_into(&self, thread: u32, file: &Path) -> Result<(), Refusal> {
        let _hook = MessageHook::set(thread, file).map_err(|error| {
            tracing::warn!(%error, "Windows won't load the hook into the game");
            Refusal::NotAllowed
        })?;
        let end = Instant::now() + LOADING;
        // SAFETY: the string is live for the call.
        let start = unsafe { RegisterWindowMessageW(&HSTRING::from(START_MESSAGE)) };
        while !self.shared().has_reached(Stage::Loaded) {
            self.check()?;
            if Instant::now() > end {
                return Err(Refusal::NotAllowed);
            }
            let session = WPARAM(self.session as usize);
            // SAFETY: the message carries a number, not a pointer.
            let posted = unsafe { PostThreadMessageW(thread, start, session, LPARAM(0)) };
            if let Err(error) = posted {
                tracing::debug!(%error, "the game takes no message yet");
            }
            thread::sleep(LOOK);
        }
        Ok(())
    }

    pub fn wait_for_frames(&self, patience: Duration) -> Result<Option<Size>, Refusal> {
        let end = Instant::now() + patience;
        loop {
            self.check()?;
            if self.shared().has_reached(Stage::Presenting) {
                let (width, height) = self.shared().size();
                return Ok(Some(Size { width, height }));
            }
            if Instant::now() >= end {
                return Ok(None);
            }
            thread::sleep(LOOK.min(patience));
        }
    }

    pub fn log_what_it_met(&self) {
        let shared = self.shared();
        let (presents, obstacle) = (shared.presents(), shared.obstacle());
        let is_hooked = shared.has_reached(Stage::Hooked);
        tracing::warn!(is_hooked, presents, ?obstacle, "the hook has no frame to copy");
    }

    fn check(&self) -> Result<(), Refusal> {
        self.shared().refusal().map_or(Ok(()), |refusal| {
            let detail = self.shared().detail();
            tracing::warn!(?refusal, detail, "the hook can't record this game");
            Err(refusal.into())
        })
    }

    fn shared(&self) -> &Shared {
        self.memory.shared()
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.shared().end();
    }
}

struct MessageHook(HHOOK);

impl MessageHook {
    fn set(thread: u32, file: &Path) -> windows::core::Result<Self> {
        let name = format!("{HOOK_PROCEDURE}\0");
        // SAFETY: the file is rewind's own, and its function by this name is a hook
        // procedure. It stays loaded for as long as rewind runs.
        unsafe {
            let module = LoadLibraryW(&HSTRING::from(file))?;
            let procedure = GetProcAddress(module, PCSTR(name.as_ptr()))
                .ok_or_else(windows::core::Error::from_thread)?;
            let procedure = std::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                unsafe extern "system" fn(
                    i32,
                    WPARAM,
                    LPARAM,
                ) -> windows::Win32::Foundation::LRESULT,
            >(procedure);
            let module = Some(HINSTANCE(module.0));
            Ok(Self(SetWindowsHookExW(WH_GETMESSAGE, Some(procedure), module, thread)?))
        }
    }
}

impl Drop for MessageHook {
    fn drop(&mut self) {
        // SAFETY: the hook is set and removed once.
        let _removed = unsafe { UnhookWindowsHookEx(self.0) };
    }
}

pub struct Capture {
    thread: Option<JoinHandle<Result<(), Refusal>>>,
    stop: Arc<OwnedHandle>,
    failed: Arc<AtomicBool>,
}

impl Capture {
    pub fn start(
        gpu: &Gpu,
        link: Link,
        on_frame: OnFrame,
        on_lost: Box<dyn Fn(u64) + Send>,
    ) -> Result<Self, Refusal> {
        let stop = Arc::new(create_stop_event()?);
        let failed = Arc::new(AtomicBool::new(false));
        let copied = create_event(&HSTRING::new())?;
        let mut reader = Reader {
            gpu: gpu.clone(),
            link,
            stop: Arc::clone(&stop),
            copied,
            textures: Default::default(),
            fence: None,
            lost: 0,
            slowest: 0,
            on_frame,
            on_lost,
        };
        let fails = Arc::clone(&failed);
        let thread = thread::Builder::new().name("game capture".to_owned()).spawn(move || {
            let result = reader.run();
            fails.store(result.is_err(), Ordering::Release);
            result
        })?;
        Ok(Self { thread: Some(thread), stop, failed })
    }

    pub fn has_failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }

    pub fn stop(mut self) -> Result<(), Refusal> {
        self.end()
    }

    fn end(&mut self) -> Result<(), Refusal> {
        // SAFETY: the event is open.
        unsafe { SetEvent(raw(&self.stop))? };
        let ended = self.thread.take().map(JoinHandle::join);
        ended.map_or(Ok(()), |ended| ended.unwrap_or(Err(Refusal::FailedInGame)))
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        if self.thread.is_some()
            && let Err(error) = self.end()
        {
            tracing::error!(%error, "the game capture failed");
        }
    }
}

struct Reader {
    gpu: Gpu,
    link: Link,
    stop: Arc<OwnedHandle>,
    copied: OwnedHandle,
    textures: [Option<(u64, Texture)>; SLOTS],
    fence: Option<(u64, SharedFence)>,
    lost: u64,
    slowest: u64,
    on_frame: OnFrame,
    on_lost: Box<dyn Fn(u64) + Send>,
}

impl Reader {
    fn run(&mut self) -> Result<(), Refusal> {
        self.link.shared().start_recording();
        let mut woken = self.read_all()?;
        while woken == Woken::ToLook {
            self.link.check()?;
            woken = self.wait_for(&self.link.event);
            if woken == Woken::ToLook {
                woken = self.read_all()?;
            }
        }
        self.read_all()?;
        tracing::info!(slowest_hook_ticks = self.slowest, "the game capture ended");
        Ok(())
    }

    fn read_all(&mut self) -> Result<Woken, Refusal> {
        let mut woken = Woken::ToLook;
        while let Some((slot, frame)) = self.link.shared().next_frame() {
            woken = self.read(slot, frame)?;
            if woken == Woken::ByStop {
                break;
            }
            self.link.shared().release_frame();
        }
        self.report_lost();
        Ok(woken)
    }

    fn read(&mut self, slot: usize, frame: Frame) -> Result<Woken, Refusal> {
        self.slowest = self.slowest.max(frame.hook_ticks);
        if let Err(error) = self.open(slot, frame) {
            tracing::warn!(%error, "a frame is gone: the game has replaced its texture");
            (self.on_lost)(1);
            return Ok(Woken::ToLook);
        }
        let (Some((_, texture)), Some((_, fence))) = (&self.textures[slot], &self.fence) else {
            return Ok(Woken::ToLook);
        };
        if !fence.has_passed(frame.fence_value) {
            fence.signal_at(frame.fence_value, raw(&self.copied))?;
            while !fence.has_passed(frame.fence_value) {
                match self.wait_for(&self.copied) {
                    Woken::ToLook => {}
                    Woken::ByStop => return Ok(Woken::ByStop),
                    Woken::ByGameEnd => {
                        (self.on_lost)(1);
                        return Ok(Woken::ByGameEnd);
                    }
                }
            }
        }
        let may_be_signalled_without_its_copy =
            fence.is_of_removed_device() || !is_open(self.link.window);
        if may_be_signalled_without_its_copy {
            (self.on_lost)(1);
            return Ok(Woken::ToLook);
        }
        if !is_minimised(self.link.window) {
            (self.on_frame)(texture, ticks(frame.presented_at as i64)?)?;
        }
        Ok(Woken::ToLook)
    }

    fn open(&mut self, slot: usize, frame: Frame) -> Result<(), d3d::Error> {
        let (process, session) = (self.link.process, self.link.session);
        if self.fence.as_ref().is_none_or(|(number, _)| *number != frame.fence) {
            let name = fence_name(process, session, frame.fence);
            self.fence = Some((frame.fence, SharedFence::open(&self.gpu, &name)?));
        }
        if self.textures[slot].as_ref().is_none_or(|(number, _)| *number != frame.texture) {
            let name = texture_name(process, session, frame.texture);
            self.textures[slot] = Some((frame.texture, d3d::open_texture(&self.gpu, &name)?));
        }
        Ok(())
    }

    fn report_lost(&mut self) {
        let lost = self.link.shared().lost();
        if lost != self.lost {
            tracing::warn!(frames = lost - self.lost, "lost frames: rewind is behind the game");
            (self.on_lost)(lost - self.lost);
            self.lost = lost;
        }
    }

    fn wait_for(&self, event: &OwnedHandle) -> Woken {
        let handles = [raw(&self.stop), raw(&self.link.game), raw(event)];
        // SAFETY: all three handles are open.
        let woken = unsafe { WaitForMultipleObjects(&handles, false, WAKE_MILLISECONDS) };
        match woken.0.wrapping_sub(WAIT_OBJECT_0.0) {
            0 => Woken::ByStop,
            1 => Woken::ByGameEnd,
            _ => Woken::ToLook,
        }
    }
}

#[derive(PartialEq, Eq)]
enum Woken {
    ByStop,
    ByGameEnd,
    ToLook,
}

fn raw(handle: &OwnedHandle) -> HANDLE {
    HANDLE(handle.as_raw_handle())
}

fn create_stop_event() -> windows::core::Result<OwnedHandle> {
    // SAFETY: the handle is new and closed once.
    unsafe { Ok(OwnedHandle::from_raw_handle(CreateEventW(None, true, false, None)?.0)) }
}

fn create_event(name: &HSTRING) -> windows::core::Result<OwnedHandle> {
    // SAFETY: the handle is new and closed once. An empty name is no name.
    unsafe {
        let event = if name.is_empty() {
            CreateEventW(None, false, false, None)?
        } else {
            CreateEventW(None, false, false, name)?
        };
        Ok(OwnedHandle::from_raw_handle(event.0))
    }
}

fn open_process(process: u32) -> Result<OwnedHandle, Refusal> {
    let access = PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION;
    // SAFETY: the handle is new and closed once.
    unsafe {
        let handle = OpenProcess(access, false, process).map_err(|_| Refusal::NotAllowed)?;
        Ok(OwnedHandle::from_raw_handle(handle.0))
    }
}

fn is_32_bit(process: &OwnedHandle) -> windows::core::Result<bool> {
    let mut is_32_bit = BOOL(0);
    // SAFETY: the handle is open, and the pointer refers to a live local.
    unsafe { IsWow64Process(raw(process), &mut is_32_bit)? };
    Ok(is_32_bit.as_bool())
}

fn copy_of_hook() -> Result<PathBuf, Refusal> {
    let source = env::current_exe()?.with_file_name(HOOK_FILE);
    let bytes = fs::read(&source).map_err(|_| Refusal::FileMissing(source))?;
    let folder = folders::data().map_err(io::Error::other)?.join("hook");
    Ok(copy_into(&folder, &bytes)?)
}

fn copy_into(folder: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
    fs::create_dir_all(folder)?;
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    let version = env!("CARGO_PKG_VERSION");
    let name = format!("{COPY_PREFIX}{version}-{:016x}.dll", hasher.finish());
    let copy = folder.join(&name);
    if !fs::read(&copy).is_ok_and(|existing| existing == bytes) {
        fs::write(&copy, bytes)?;
    }
    for entry in fs::read_dir(folder)?.flatten() {
        let other = entry.file_name();
        if other != *name && other.to_string_lossy().starts_with(COPY_PREFIX) {
            let _a_game_still_uses_it = fs::remove_file(entry.path());
        }
    }
    Ok(copy)
}

#[cfg(test)]
mod tests {
    use std::os::windows::fs::OpenOptionsExt;

    use super::*;

    #[test]
    fn an_update_gets_a_file_of_its_own_and_removes_the_unused_one() {
        let folder = env::temp_dir().join(format!("rewind-hook-{}", std::process::id()));
        let first = copy_into(&folder, b"first").unwrap();
        assert_eq!(copy_into(&folder, b"first").unwrap(), first);
        fs::write(folder.join("notes.txt"), "stays").unwrap();
        let second = copy_into(&folder, b"second").unwrap();
        assert_ne!(first, second);
        assert_eq!(fs::read(&second).unwrap(), b"second");
        assert!(!first.exists());
        assert!(folder.join("notes.txt").exists());
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn an_update_leaves_a_file_that_a_game_has_loaded() {
        let folder = env::temp_dir().join(format!("rewind-hook-used-{}", std::process::id()));
        let first = copy_into(&folder, b"first").unwrap();
        let loaded = fs::OpenOptions::new().read(true).share_mode(1).open(&first).unwrap();
        let second = copy_into(&folder, b"second").unwrap();
        assert_eq!(fs::read(&second).unwrap(), b"second");
        assert!(first.exists());
        drop(loaded);
        fs::remove_dir_all(&folder).unwrap();
    }
}
