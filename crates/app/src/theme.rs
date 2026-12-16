//! Neutral dark palette after the Codex desktop app. The charcoal frame
//! (title bar, sidebar, status bar) surrounds a slightly lighter work area.
//! One blue accent; green, amber and red only carry meaning.
//! Phase 1 moves this into a full theme module.

/// Work area behind the review.
pub const EDITOR: u32 = 0x212121;
/// Frame: sidebar, status bar and the native title bar.
pub const SIDEBAR: u32 = 0x181818;
/// Terminal background.
pub const PANEL: u32 = 0x1b1b1b;
/// Bars, banners and cards inside the work area.
pub const SURFACE: u32 = 0x282828;
pub const TAB_ACTIVE: u32 = 0x2f2f2f;
pub const ROW_HEIGHT: f32 = 24.;
pub const BORDER: u32 = 0x2c2c2c;
pub const SELECTION: u32 = 0x383838;
pub const TEXT: u32 = 0xe8e8e8;
pub const TEXT_MUTED: u32 = 0x9b9b9b;
pub const TEXT_FAINT: u32 = 0x6b6b6b;

/// The one accent: focus, links, selected markers and drag handles.
pub const ACCENT: u32 = 0x339cff;
/// Filled primary buttons.
pub const PRIMARY: u32 = 0x2b74c9;

pub const SUCCESS: u32 = 0x5cc98a;
pub const SUCCESS_BG: u32 = 0x1c3226;
pub const WARNING: u32 = 0xe6b450;
pub const WARNING_BG: u32 = 0x3a2f17;
pub const WARNING_BORDER: u32 = 0x6b5320;
pub const DANGER: u32 = 0xf07a7a;
pub const DANGER_BG: u32 = 0x3b2023;

pub const DIFF_ADDED: u32 = 0x1d2f24;
pub const DIFF_REMOVED: u32 = 0x352022;
pub const DIFF_HEADER: u32 = SURFACE;
/// Changed words inside a paired line.
pub const DIFF_ADDED_WORD: u32 = 0x2c5a3b;
pub const DIFF_REMOVED_WORD: u32 = 0x6a2d33;
/// The current hunk in Continuous.
pub const DIFF_CURRENT: u32 = 0x1f2f40;
/// Terminal text selection, as in Windows Terminal.
pub const TERMINAL_SELECTION: u32 = 0x264f78;

pub const UI_FONT: &str = if cfg!(target_os = "macos") {
    ".SystemUIFont"
} else {
    "Segoe UI"
};
pub const MONO_FONT: &str = if cfg!(target_os = "macos") {
    "Menlo"
} else {
    "Cascadia Mono"
};
