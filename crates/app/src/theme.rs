//! Neutral dark palette after the Codex desktop app: a charcoal sidebar framing a
//! slightly lighter, rounded work area, quiet borders and a single blue accent.
//! Phase 1 moves this into a full theme module.

pub const EDITOR: u32 = 0x212121;
pub const SIDEBAR: u32 = 0x181818;
pub const PANEL: u32 = 0x1c1c1c;
pub const TAB_ACTIVE: u32 = 0x2f2f2f;
pub const ROW_HEIGHT: f32 = 24.;
pub const BORDER: u32 = 0x2e2e2e;
pub const SELECTION: u32 = 0x303030;
pub const HOVER: u32 = 0x282828;
pub const TEXT: u32 = 0xececec;
pub const TEXT_MUTED: u32 = 0x8f8f8f;
/// The one accent: active items, unread dots and drag handles.
pub const ACCENT: u32 = 0x339cff;

pub const DIFF_ADDED: u32 = 0x1d3325;
pub const DIFF_REMOVED: u32 = 0x3d2023;
pub const DIFF_HEADER: u32 = 0x262626;

pub const UI_FONT: &str = "Segoe UI";
pub const MONO_FONT: &str = "Cascadia Mono";
