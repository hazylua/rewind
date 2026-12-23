use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, Result, w};

// Windows only captures windows that have a taskbar button.
const EXTENDED_STYLE: WINDOW_EX_STYLE = WINDOW_EX_STYLE(WS_EX_NOACTIVATE.0 | WS_EX_APPWINDOW.0);
const STYLE: WINDOW_STYLE = WINDOW_STYLE(WS_CAPTION.0 | WS_SYSMENU.0 | WS_MINIMIZEBOX.0);

pub struct Window(pub HWND);

impl Window {
    pub fn open(title: &str, (width, height): (u32, u32), hidden: bool) -> Result<Self> {
        let class = WNDCLASSW {
            lpfnWndProc: Some(receive),
            lpszClassName: w!("rewind-test-game"),
            ..Default::default()
        };
        // SAFETY: the class name and the procedure live as long as the program.
        let window = unsafe {
            RegisterClassW(&class);
            CreateWindowExW(
                EXTENDED_STYLE,
                class.lpszClassName,
                &HSTRING::from(title),
                STYLE,
                60,
                60,
                width as i32,
                height as i32,
                None,
                None,
                None,
                None,
            )?
        };
        let window = Self(window);
        window.resize(width, height)?;
        if !hidden {
            // SAFETY: the window is open.
            let _was_visible = unsafe { ShowWindow(window.0, SW_SHOWNOACTIVATE) };
        }
        Ok(window)
    }

    pub fn id(&self) -> usize {
        self.0.0 as usize
    }

    pub fn resize(&self, width: u32, height: u32) -> Result<()> {
        let mut outer = RECT { left: 0, top: 0, right: width as i32, bottom: height as i32 };
        // SAFETY: the pointer refers to a live local, and the window is open.
        unsafe {
            AdjustWindowRectEx(&mut outer, STYLE, false, EXTENDED_STYLE)?;
            let (width, height) = (outer.right - outer.left, outer.bottom - outer.top);
            let flags = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE;
            SetWindowPos(self.0, None, 0, 0, width, height, flags)
        }
    }

    pub fn handle_messages(&self) -> bool {
        let mut message = MSG::default();
        // SAFETY: the pointer refers to a live local that Windows fills in.
        unsafe {
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                if message.message == WM_QUIT {
                    return false;
                }
                let _had_text = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        true
    }
}

unsafe extern "system" fn receive(
    window: HWND,
    message: u32,
    wide: WPARAM,
    long: LPARAM,
) -> LRESULT {
    // SAFETY: Windows passes the arguments of a real message.
    unsafe {
        if message == WM_DESTROY {
            PostQuitMessage(0);
            return LRESULT(0);
        }
        DefWindowProcW(window, message, wide, long)
    }
}
