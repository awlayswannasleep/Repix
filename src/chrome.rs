// SPDX-License-Identifier: GPL-3.0-or-later
//! Window chrome: repaints the native Windows caption in the app's own gray so
//! the frame reads as part of the UI instead of a stock Windows title bar.
//!
//! This keeps the real caption — snapping, dragging, resizing and the system
//! buttons all behave exactly as Windows users expect; only the colors change.
//! The color attributes need Windows 11 (build 22000+); older systems reject
//! them and simply keep the default frame.

use eframe::egui::Color32;
use raw_window_handle::HasWindowHandle;

/// Paints caption, border and caption text of `window`.
#[cfg(windows)]
pub fn tint_titlebar(window: &impl HasWindowHandle, caption: Color32, text: Color32) {
    use raw_window_handle::RawWindowHandle;
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::Graphics::Dwm::{
        DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
    };

    let Ok(handle) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::Win32(win32) = handle.as_raw() else {
        return;
    };
    let hwnd = win32.hwnd.get() as HWND;

    // Dark mode first: it decides the hover/press shading of the system
    // buttons, which the color attributes below do not touch.
    set(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &1i32);
    set(hwnd, DWMWA_CAPTION_COLOR, &colorref(caption));
    set(hwnd, DWMWA_BORDER_COLOR, &colorref(caption));
    set(hwnd, DWMWA_TEXT_COLOR, &colorref(text));
}

#[cfg(not(windows))]
pub fn tint_titlebar(_window: &impl HasWindowHandle, _caption: Color32, _text: Color32) {}

/// DWM wants a COLORREF: `0x00BBGGRR`.
#[cfg(windows)]
fn colorref(c: Color32) -> u32 {
    (c.r() as u32) | ((c.g() as u32) << 8) | ((c.b() as u32) << 16)
}

/// Sets one DWM attribute, ignoring the `HRESULT`: an attribute this Windows
/// build does not know about just leaves that part of the frame stock.
#[cfg(windows)]
fn set<T>(hwnd: windows_sys::Win32::Foundation::HWND, attribute: i32, value: &T) {
    use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            attribute as u32,
            (value as *const T).cast(),
            std::mem::size_of::<T>() as u32,
        );
    }
}
