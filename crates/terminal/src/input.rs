//! Convert keyboard events into bytes for the active terminal mode.
use alacritty_terminal::term::TermMode;

#[derive(Default, Debug)]
pub struct TerminalKey {
    pub key: String,
    pub text: Option<String>,
    pub control: bool,
    pub alt: bool,
    pub shift: bool,
}

impl TerminalKey {
    pub(super) fn encode(self, mode: TermMode) -> Vec<u8> {
        let modifier =
            1 + u8::from(self.shift) + 2 * u8::from(self.alt) + 4 * u8::from(self.control);
        let key = self.key.as_str();
        let suffix = match key {
            "up" => "A",
            "down" => "B",
            "right" => "C",
            "left" => "D",
            "home" => "H",
            "end" => "F",
            "f1" => "P",
            "f2" => "Q",
            "f3" => "R",
            "f4" => "S",
            _ => "",
        };
        if !suffix.is_empty() {
            return if modifier > 1 {
                format!("\x1b[1;{modifier}{suffix}")
            } else if mode.contains(TermMode::APP_CURSOR) || key.starts_with('f') {
                format!("\x1bO{suffix}")
            } else {
                format!("\x1b[{suffix}")
            }
            .into_bytes();
        }
        let code = match key {
            "insert" => 2,
            "delete" => 3,
            "pageup" => 5,
            "pagedown" => 6,
            "f5" => 15,
            "f6" => 17,
            "f7" => 18,
            "f8" => 19,
            "f9" => 20,
            "f10" => 21,
            "f11" => 23,
            "f12" => 24,
            _ => 0,
        };
        if code != 0 {
            return if modifier > 1 {
                format!("\x1b[{code};{modifier}~")
            } else {
                format!("\x1b[{code}~")
            }
            .into_bytes();
        }

        let mut bytes = match key {
            "enter" => vec![b'\r'],
            "escape" => vec![0x1b],
            "tab" if self.shift => b"\x1b[Z".to_vec(),
            "tab" => vec![b'\t'],
            "backspace" => vec![if self.control { 8 } else { 127 }],
            "space" if self.control => vec![0],
            "space" => vec![b' '],
            _ if self.control => match key.as_bytes() {
                [c @ (b'a'..=b'z' | b'@'..=b'_')] => vec![c & 0x1f],
                _ => return Vec::new(),
            },
            _ => self.text.unwrap_or_default().into_bytes(),
        };
        if self.alt && !bytes.is_empty() {
            bytes.insert(0, 0x1b);
        }
        bytes
    }
}

/// What a wheel step should do in the current mode. `None` scrolls local history.
/// Positive `lines` scroll back. `column` and `row` are zero-based viewport cells.
pub(super) fn wheel(
    mode: TermMode,
    lines: i32,
    column: usize,
    row: usize,
    shift: bool,
) -> Option<Vec<u8>> {
    if lines == 0 {
        return Some(Vec::new());
    }
    let count = lines.unsigned_abs().min(50) as usize;
    let up = lines > 0;
    // Shift always scrolls local history, as in most terminals.
    if !shift && mode.intersects(TermMode::MOUSE_MODE) {
        let button = if up { 64 } else { 65 };
        let one = if mode.contains(TermMode::SGR_MOUSE) {
            format!("\x1b[<{button};{};{}M", column + 1, row + 1).into_bytes()
        } else {
            let cell = |n: usize| u8::try_from(32 + n + 1).ok().filter(|b| *b < 255);
            let (Some(x), Some(y)) = (cell(column), cell(row)) else {
                return Some(Vec::new());
            };
            vec![0x1b, b'[', b'M', 32 + button, x, y]
        };
        return Some(one.repeat(count));
    }
    if !shift && mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL) {
        let app = mode.contains(TermMode::APP_CURSOR);
        let key: &[u8] = match (up, app) {
            (true, true) => b"\x1bOA",
            (true, false) => b"\x1b[A",
            (false, true) => b"\x1bOB",
            (false, false) => b"\x1b[B",
        };
        return Some(key.repeat(count));
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Middle,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseAction {
    Press,
    Release,
    /// Movement with the button held.
    Drag,
}

/// Encode a click for a program that enabled mouse reporting. `None` when the
/// program did not ask for this event, so the terminal keeps it.
pub(super) fn mouse(
    mode: TermMode,
    button: MouseButton,
    action: MouseAction,
    column: usize,
    row: usize,
) -> Option<Vec<u8>> {
    if !mode.intersects(TermMode::MOUSE_MODE) {
        return None;
    }
    if action == MouseAction::Drag
        && !mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION)
    {
        return None;
    }
    let mut code: u8 = match button {
        MouseButton::Left => 0,
        MouseButton::Middle => 1,
        MouseButton::Right => 2,
    };
    if action == MouseAction::Drag {
        code += 32;
    }
    if mode.contains(TermMode::SGR_MOUSE) {
        let end = if action == MouseAction::Release {
            'm'
        } else {
            'M'
        };
        return Some(format!("\x1b[<{code};{};{}{end}", column + 1, row + 1).into_bytes());
    }
    if action == MouseAction::Release {
        code = 3;
    }
    let cell = |n: usize| u8::try_from(32 + n + 1).ok().filter(|b| *b < 255);
    let (x, y) = (cell(column)?, cell(row)?);
    Some(vec![0x1b, b'[', b'M', 32 + code, x, y])
}

pub(super) fn paste(text: &str, mode: TermMode) -> anyhow::Result<Vec<u8>> {
    // Clipboard contents cannot inject control keys or end bracketed paste.
    let clean: String = text
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\r' | '\n' | '\t'))
        .collect();
    if mode.contains(TermMode::BRACKETED_PASTE) {
        return Ok(format!("\x1b[200~{clean}\x1b[201~").into_bytes());
    }
    anyhow::ensure!(
        !clean.contains(['\n', '\r']),
        "Paste one line at a time in this shell."
    );
    Ok(clean.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_keys_navigation_and_unicode() {
        let key = |k: &str| TerminalKey {
            key: k.into(),
            ..Default::default()
        };
        let plain = TermMode::empty();
        assert_eq!(
            TerminalKey {
                control: true,
                ..key("c")
            }
            .encode(plain),
            [3]
        );
        assert_eq!(key("enter").encode(plain), b"\r");
        assert_eq!(key("up").encode(plain), b"\x1b[A");
        assert_eq!(key("left").encode(TermMode::APP_CURSOR), b"\x1bOD");
        assert_eq!(
            TerminalKey {
                shift: true,
                ..key("f7")
            }
            .encode(plain),
            b"\x1b[18;2~"
        );
        assert_eq!(
            TerminalKey {
                text: Some("\u{e9}".into()),
                ..key("e")
            }
            .encode(plain),
            [195, 169]
        );
    }

    #[test]
    fn wheel_reports_mouse_uses_arrows_or_scrolls_history() {
        let plain = TermMode::empty();
        assert_eq!(wheel(plain, 3, 0, 0, false), None);
        let sgr = TermMode::MOUSE_REPORT_CLICK | TermMode::SGR_MOUSE;
        assert_eq!(wheel(sgr, 1, 4, 2, false).unwrap(), b"\x1b[<64;5;3M");
        assert_eq!(
            wheel(sgr, -2, 0, 0, false).unwrap(),
            b"\x1b[<65;1;1M\x1b[<65;1;1M"
        );
        assert_eq!(
            wheel(TermMode::MOUSE_REPORT_CLICK, 1, 0, 0, false).unwrap(),
            [0x1b, b'[', b'M', 96, 33, 33]
        );
        assert_eq!(wheel(sgr, 1, 0, 0, true), None);
        let alt = TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL;
        assert_eq!(wheel(alt, -1, 0, 0, false).unwrap(), b"\x1b[B");
        assert_eq!(
            wheel(alt | TermMode::APP_CURSOR, 2, 0, 0, false).unwrap(),
            b"\x1bOA\x1bOA"
        );
        assert_eq!(wheel(TermMode::ALT_SCREEN, 1, 0, 0, false), None);
    }

    #[test]
    fn clicks_reach_only_programs_that_ask_for_them() {
        use MouseAction::*;
        let plain = TermMode::empty();
        assert_eq!(mouse(plain, MouseButton::Left, Press, 0, 0), None);
        let sgr = TermMode::MOUSE_REPORT_CLICK | TermMode::SGR_MOUSE;
        assert_eq!(
            mouse(sgr, MouseButton::Left, Press, 9, 2).unwrap(),
            b"\x1b[<0;10;3M"
        );
        assert_eq!(
            mouse(sgr, MouseButton::Left, Release, 9, 2).unwrap(),
            b"\x1b[<0;10;3m"
        );
        assert_eq!(
            mouse(sgr, MouseButton::Right, Press, 0, 0).unwrap(),
            b"\x1b[<2;1;1M"
        );
        assert_eq!(mouse(sgr, MouseButton::Left, Drag, 1, 1), None);
        assert_eq!(
            mouse(sgr | TermMode::MOUSE_DRAG, MouseButton::Left, Drag, 1, 1).unwrap(),
            b"\x1b[<32;2;2M"
        );
        let x10 = TermMode::MOUSE_REPORT_CLICK;
        assert_eq!(
            mouse(x10, MouseButton::Left, Press, 0, 0).unwrap(),
            [0x1b, b'[', b'M', 32, 33, 33]
        );
        assert_eq!(
            mouse(x10, MouseButton::Left, Release, 0, 0).unwrap(),
            [0x1b, b'[', b'M', 35, 33, 33]
        );
        assert_eq!(mouse(x10, MouseButton::Left, Press, 300, 0), None);
    }

    #[test]
    fn paste_cannot_send_an_interrupt_or_break_out_of_brackets() {
        assert_eq!(paste("a\x03b", TermMode::empty()).unwrap(), b"ab");
        assert!(paste("first\r\nsecond", TermMode::empty()).is_err());
        assert_eq!(
            paste("a\x1b[201~\nb", TermMode::BRACKETED_PASTE).unwrap(),
            b"\x1b[200~a[201~\nb\x1b[201~"
        );
    }
}
