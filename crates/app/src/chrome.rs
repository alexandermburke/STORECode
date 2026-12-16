//! Native window frame. Windows keeps its own title bar, snap layouts and
//! caption buttons; DWM only recolors them to match the app's frame.
#[cfg(windows)]
use crate::theme;
use gpui_kit::Window;

/// Keep visible shortcut hints in sync with the platform keymap.
pub const fn shortcut(default: &'static str, mac: &'static str) -> &'static str {
    if cfg!(target_os = "macos") {
        mac
    } else {
        default
    }
}

/// Windows COLORREF is 0x00BBGGRR.
#[cfg(any(windows, test))]
fn colorref(rgb: u32) -> u32 {
    let [_, r, g, b] = rgb.to_be_bytes();
    u32::from_le_bytes([r, g, b, 0])
}

/// Paint the caption, caption text and border in the frame colors. Older
/// Windows builds ignore attributes they do not know, which is harmless.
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
            // SAFETY: hwnd belongs to this live window and value is a u32 the
            // attribute expects (a BOOL or COLORREF).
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

/// Close the console that Windows opens when the app starts from Explorer.
/// A console shared with a shell or `cargo run` stays, and so do the
/// command-line tools, which never reach this call.
#[cfg(windows)]
pub fn drop_own_console() {
    use windows_sys::Win32::System::Console::{FreeConsole, GetConsoleProcessList};
    let mut ids = [0u32; 2];
    // SAFETY: the pointer and length describe the same array. FreeConsole
    // takes no arguments and only detaches this process.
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
