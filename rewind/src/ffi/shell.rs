use std::ops::RangeInclusive;

use windows::Win32::Foundation::{ERROR_SUCCESS, HWND};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::Shell::{
    NIF_INFO, NIIF_WARNING, NIM_MODIFY, NOTIFYICONDATAW, Shell_NotifyIconW, ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXSMICON, SPI_GETWHEELSCROLLCHARS, SPI_GETWHEELSCROLLLINES, SW_SHOWNORMAL,
    SYSTEM_PARAMETERS_INFO_ACTION, SystemParametersInfoW,
};
use windows::core::{HSTRING, PCWSTR, w};

const ICON_NUMBERS: RangeInclusive<u32> = 1..=8;

pub fn notify(icon_window: usize, title: &str, text: &str) -> bool {
    let mut notification = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: HWND(icon_window as *mut _),
        uFlags: NIF_INFO,
        dwInfoFlags: NIIF_WARNING,
        ..Default::default()
    };
    copy_text(title, &mut notification.szInfoTitle);
    copy_text(text, &mut notification.szInfo);
    ICON_NUMBERS.into_iter().any(|number| {
        notification.uID = number;
        // SAFETY: the pointer refers to a live local with its size in it, and any window
        // and number may be passed.
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &notification) }.as_bool()
    })
}

pub fn open_page(url: &str) {
    let url = HSTRING::from(url);
    // SAFETY: the strings end with a zero and outlive the call, and the others may be left
    // out.
    unsafe {
        ShellExecuteW(None, w!("open"), &url, PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    }
}

fn copy_text(text: &str, field: &mut [u16]) {
    let room = field.len() - 1;
    for (unit, letter) in field[..room].iter_mut().zip(text.encode_utf16()) {
        *unit = letter;
    }
}

pub fn is_taskbar_light() -> bool {
    let mut value = 0u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: the value is a DWORD, and the pointer and size describe a live local
    // `u32`.
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("SystemUsesLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut value).cast()),
            Some(&raw mut size),
        )
    };
    read == ERROR_SUCCESS && value != 0
}

pub fn small_icon_size() -> u32 {
    // SAFETY: reading a system metric has no preconditions.
    let size = unsafe { GetSystemMetrics(SM_CXSMICON) };
    u32::try_from(size).unwrap_or(0)
}

/// How many lines one notch of the wheel scrolls. `u32::MAX` stands for a whole page.
pub fn wheel_lines() -> Option<u32> {
    number_setting(SPI_GETWHEELSCROLLLINES)
}

/// How many characters one notch of a sideways wheel scrolls.
pub fn wheel_characters() -> Option<u32> {
    number_setting(SPI_GETWHEELSCROLLCHARS)
}

fn number_setting(setting: SYSTEM_PARAMETERS_INFO_ACTION) -> Option<u32> {
    let mut value = 0u32;
    // SAFETY: both settings above are one `u32`, and the pointer refers to a live local one.
    let read = unsafe {
        SystemParametersInfoW(setting, 0, Some((&raw mut value).cast()), Default::default())
    };
    read.is_ok().then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_text_is_cut_and_still_ends_with_a_zero() {
        let mut field = [0; 4];
        copy_text("ab", &mut field);
        assert_eq!(field, [97, 98, 0, 0]);
        copy_text("abcdef", &mut field);
        assert_eq!(field, [97, 98, 99, 0]);
    }

    #[test]
    fn a_window_without_an_icon_shows_no_notification() {
        assert!(!notify(0, "title", "text"));
    }

    #[test]
    fn windows_says_how_far_the_wheel_scrolls() {
        assert!(wheel_lines().is_some());
        assert!(wheel_characters().is_some());
    }
}
