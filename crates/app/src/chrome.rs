//! Use DWM for color. Let Windows handle the title bar, buttons and snap layouts.
#[cfg(windows)]
use crate::theme;
use gpui_kit::Window;

/// Match shortcut hints to the platform.
pub const fn shortcut(default: &'static str, mac: &'static str) -> &'static str {
    if cfg!(target_os = "macos") {
        mac
    } else {
        default
    }
}

/// Windows expects COLORREF in 0x00BBGGRR order.
#[cfg(any(windows, test))]
fn colorref(rgb: u32) -> u32 {
    let [_, r, g, b] = rgb.to_be_bytes();
    u32::from_le_bytes([r, g, b, 0])
}

/// Match the frame colors. Older Windows builds ignore unsupported settings.
pub fn match_title_bar(window: &Window) {
    #[cfg(windows)]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use windows_sys::Win32::Graphics::Dwm::{
            DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
        };
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return;
        };
        let RawWindowHandle::Win32(win32) = handle.as_raw() else {
            return;
        };
        let hwnd = win32.hwnd.get() as windows_sys::Win32::Foundation::HWND;
        let set = |attribute: i32, value: u32| {
            // SAFETY: hwnd is live. Each attribute expects a 32-bit BOOL or COLORREF.
            unsafe {
                DwmSetWindowAttribute(
                    hwnd,
                    attribute as u32,
                    &value as *const u32 as *const core::ffi::c_void,
                    std::mem::size_of::<u32>() as u32,
                );
            }
        };
        set(DWMWA_USE_IMMERSIVE_DARK_MODE, 1);
        set(DWMWA_CAPTION_COLOR, colorref(theme::SIDEBAR));
        set(DWMWA_TEXT_COLOR, colorref(theme::TEXT_MUTED));
        set(DWMWA_BORDER_COLOR, colorref(theme::SIDEBAR));
    }
    #[cfg(not(windows))]
    let _ = window;
}

/// Detach the app's own console on Explorer launch. Leave shared consoles alone.
/// CLI tools skip this call.
#[cfg(windows)]
pub fn drop_own_console() {
    use windows_sys::Win32::System::Console::{FreeConsole, GetConsoleProcessList};
    let mut ids = [0u32; 2];
    // SAFETY: The pointer and length match this array.
    // FreeConsole only detaches this process.
    unsafe {
        if GetConsoleProcessList(ids.as_mut_ptr(), ids.len() as u32) == 1 {
            FreeConsole();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::colorref;

    #[test]
    fn colors_use_windows_byte_order() {
        assert_eq!(colorref(0x123456), 0x563412);
        assert_eq!(colorref(0x181818), 0x181818);
    }
}
