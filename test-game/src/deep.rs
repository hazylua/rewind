use std::hint::black_box;

use windows::Win32::System::Threading::GetCurrentThreadStackLimits;

const LEFT: usize = 100 * 1024;

pub fn run_deep<T>(run: &mut dyn FnMut() -> T) -> T {
    let mut filler = [0_u8; 1024];
    black_box(&mut filler);
    let (mut low, mut high) = (0, 0);
    // SAFETY: both pointers refer to live locals.
    unsafe { GetCurrentThreadStackLimits(&mut low, &mut high) };
    let result = if filler.as_ptr() as usize - low > LEFT { run_deep(run) } else { run() };
    black_box(&mut filler);
    result
}
