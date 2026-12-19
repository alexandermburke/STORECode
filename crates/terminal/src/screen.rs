//! Visible terminal snapshot. Count columns in cells, never UTF-8 bytes.
use alacritty_terminal::{
    event::EventListener,
    grid::Dimensions,
    term::{cell::Flags, color::Colors, point_to_viewport, Term},
    vte::ansi::{Color, CursorShape, NamedColor, Rgb},
};

#[derive(Debug, Default)]
pub struct Screen {
    pub rows: Vec<Vec<Run>>,
    pub cursor: Option<(usize, usize)>,
    pub background: u32,
    /// Lines back in history. Zero follows live output.
    pub display_offset: usize,
    /// Selected text to copy.
    pub selection: Option<String>,
    /// The program requested mouse clicks.
    pub mouse: bool,
}

#[derive(Debug)]
pub struct Run {
    pub column: usize,
    pub width: usize,
    pub text: String,
    pub foreground: u32,
    pub background: u32,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub selected: bool,
    /// Dim text, often a placeholder or suggestion.
    pub faint: bool,
}

impl Screen {
    /// Only accept a fully visible, empty Codex or Claude prompt.
    /// Skip drafts, dialogs and partially scrolled prompts.
    pub fn empty_prompt(&self) -> bool {
        if self.display_offset != 0 || self.selection.is_some() {
            return false;
        }
        let Some(text) = self.prompt() else {
            return false;
        };
        let text: Vec<_> = text.iter().filter(|(c, _)| !c.is_whitespace()).collect();
        // The cursor can hide the first placeholder character.
        match text.as_slice() {
            [] => true,
            [(_, faint)] => *faint,
            [_, rest @ ..] => rest.iter().all(|(_, faint)| *faint),
        }
    }

    /// Newer Codex versions leave blank rows around the composer instead of rules.
    /// Only trust the active input row, never a prompt quoted in terminal output.
    pub fn empty_codex_prompt(&self) -> bool {
        let Some((2, row)) = self.cursor else {
            return false;
        };
        if self.display_offset != 0 || self.selection.is_some() || row == 0 {
            return false;
        }
        let Some([above, input, below]) = self.rows.get(row - 1..=row + 1) else {
            return false;
        };
        let text = |runs: &[Run]| runs.iter().map(|r| r.text.as_str()).collect::<String>();
        if !text(input).starts_with("› ") {
            return false;
        }
        let rule = |runs: &[Run]| text(runs).starts_with("───");
        if rule(above) && rule(below) {
            return self.empty_prompt();
        }
        // Codex reserves at most two footer rows below the blank spacer.
        // A draft can have a cursor at its start, so require a dim placeholder.
        if self.rows.len() - row > 4
            || !text(above).trim().is_empty()
            || !text(below).trim().is_empty()
        {
            return false;
        }
        let mut placeholder = false;
        for run in input {
            for (i, c) in run.text.chars().enumerate() {
                if run.column + i >= 2 && !c.is_whitespace() {
                    if !run.faint {
                        return false;
                    }
                    placeholder = true;
                }
            }
        }
        placeholder
    }

    /// Read the suggested prompt from an empty box. Skip stock examples.
    pub fn suggestion(&self) -> Option<String> {
        const EXAMPLES: &[&str] = &[
            "Try \"",
            "Ask Codex",
            "Ask Claude",
            "Press ",
            "Type ",
            "Explain this codebase",
            "Summarize recent commits",
            "Implement {feature}",
            "Find and fix a bug in @filename",
            "Write tests for @filename",
            "Improve documentation in @filename",
            "Run /review on my current changes",
            "Use /skills to list available skills",
        ];
        if !self.empty_prompt() {
            return None;
        }
        let text: String = self.prompt()?.into_iter().map(|(c, _)| c).collect();
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        (text.chars().count() > 1 && !EXAMPLES.iter().any(|e| text.starts_with(e))).then_some(text)
    }

    /// Track faint text per character. Join rows with a space.
    fn prompt(&self) -> Option<Vec<(char, bool)>> {
        let is_rule = |row: &Vec<Run>| row.first().is_some_and(|r| r.text.starts_with("───"));
        let cells = |row: &Vec<Run>| -> Vec<(char, bool)> {
            row.iter()
                .flat_map(|r| r.text.chars().map(|c| (c, r.faint)))
                .collect()
        };
        let top = (1..self.rows.len()).rev().find(|&i| {
            is_rule(&self.rows[i - 1])
                && matches!(cells(&self.rows[i]).first(), Some(('›' | '❯', _)))
        })?;
        let height = self.rows[top..].iter().position(is_rule)?;
        let text = self.rows[top..top + height]
            .iter()
            .enumerate()
            .flat_map(|(i, row)| {
                let cells = cells(row).into_iter().skip(usize::from(i == 0));
                cells.chain([(' ', false)])
            })
            .collect();
        Some(text)
    }

    /// Copy visible text. Keep indentation and trim padding and trailing blank rows.
    pub fn text(&self) -> String {
        let mut text = String::new();
        for row in &self.rows {
            for run in row {
                text.push_str(&run.text);
            }
            text.truncate(text.trim_end_matches(' ').len());
            text.push('\n');
        }
        text.truncate(text.trim_end_matches('\n').len());
        text
    }

    pub(super) fn capture<T: EventListener>(term: &Term<T>) -> Self {
        let content = term.renderable_content();
        let mut rows: Vec<Vec<Run>> = (0..term.screen_lines()).map(|_| Vec::new()).collect();
        let cursor = point_to_viewport(content.display_offset, content.cursor.point)
            .filter(|p| content.cursor.shape != CursorShape::Hidden && p.line < rows.len())
            .map(|p| (p.column.0, p.line));
        let mut join = false;
        for indexed in content.display_iter {
            let cell = indexed.cell;
            let flags = cell.flags;
            if flags.contains(Flags::WIDE_CHAR_SPACER) {
                continue;
            }
            let Some(point) = point_to_viewport(content.display_offset, indexed.point) else {
                continue;
            };
            let row = &mut rows[point.line];
            let mut fg = resolve(cell.fg, content.colors);
            let mut bg = resolve(cell.bg, content.colors);
            if flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            // CLI suggestions and placeholders often use faint text.
            if flags.contains(Flags::DIM) {
                fg = blend(fg, bg, 0.55);
            }
            let faint = flags.contains(Flags::DIM);
            let bold = flags.contains(Flags::BOLD);
            let italic = flags.contains(Flags::ITALIC);
            let selected = content
                .selection
                .is_some_and(|range| range.contains(indexed.point));
            let underline = flags.intersects(Flags::ALL_UNDERLINES);
            let wide = flags.contains(Flags::WIDE_CHAR);
            let combining = cell.zerowidth().unwrap_or_default();
            // Restart shaping at the exact column after wide or zero-width glyphs.
            let simple = !wide && combining.is_empty();
            if !join
                || !simple
                || !row.last().is_some_and(|r| {
                    r.foreground == fg
                        && r.background == bg
                        && r.bold == bold
                        && r.italic == italic
                        && r.selected == selected
                        && r.underline == underline
                        && r.faint == faint
                        && r.column + r.width == point.column.0
                })
            {
                row.push(Run {
                    column: point.column.0,
                    width: 0,
                    text: String::new(),
                    foreground: fg,
                    background: bg,
                    bold,
                    italic,
                    underline,
                    selected,
                    faint,
                });
            }
            let run = row.last_mut().unwrap();
            run.width += if wide { 2 } else { 1 };
            if flags.intersects(Flags::HIDDEN | Flags::LEADING_WIDE_CHAR_SPACER) {
                run.text.push(' ');
            } else {
                run.text.push(cell.c);
                run.text.extend(combining);
            }
            join = simple;
        }
        Self {
            rows,
            cursor,
            display_offset: content.display_offset,
            mouse: content
                .mode
                .intersects(alacritty_terminal::term::TermMode::MOUSE_MODE),
            selection: term
                .selection_to_string()
                .map(|s| s.trim_end_matches(['\r', '\n']).to_owned())
                .filter(|s| !s.is_empty()),
            background: resolve(Color::Named(NamedColor::Background), content.colors),
        }
    }
}

/// Blend each channel using `amount` as the foreground share.
fn blend(fg: u32, bg: u32, amount: f32) -> u32 {
    let [_, fr, fgg, fb] = fg.to_be_bytes();
    let [_, br, bgg, bb] = bg.to_be_bytes();
    let mix = |f: u8, b: u8| (f as f32 * amount + b as f32 * (1. - amount)).round() as u8;
    u32::from_be_bytes([0, mix(fr, br), mix(fgg, bgg), mix(fb, bb)])
}

fn rgb(color: Rgb) -> u32 {
    u32::from_be_bytes([0, color.r, color.g, color.b])
}

fn resolve(color: Color, colors: &Colors) -> u32 {
    const ANSI: [u32; 16] = [
        0x000000, 0xcd3131, 0x0dbc79, 0xe5e510, 0x2472c8, 0xbc3fbc, 0x11a8cd, 0xe5e5e5, 0x666666,
        0xf14c4c, 0x23d18b, 0xf5f543, 0x3b8eea, 0xd670d6, 0x29b8db, 0xffffff,
    ];
    let index = match color {
        Color::Spec(c) => return rgb(c),
        Color::Named(name) => name as usize,
        Color::Indexed(n) => n as usize,
    };
    if let Some(c) = colors[index] {
        return rgb(c);
    }
    match index {
        0..=15 => ANSI[index],
        16..=231 => {
            let i = index - 16;
            let levels = [0, 95, 135, 175, 215, 255];
            u32::from_be_bytes([0, levels[i / 36], levels[i / 6 % 6], levels[i % 6]])
        }
        232..=255 => (8 + (index as u32 - 232) * 10) * 0x010101,
        i if i == NamedColor::Background as usize => 0x1e1e1e,
        _ => 0xcccccc,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::GridSize;
    use alacritty_terminal::{event::VoidListener, vte::ansi::Processor};

    fn parse(data: &str) -> Screen {
        let mut term = Term::new(
            Default::default(),
            &GridSize { cols: 16, rows: 3 },
            VoidListener,
        );
        let mut parser: Processor = Processor::new();
        parser.advance(&mut term, data.as_bytes());
        Screen::capture(&term)
    }

    #[test]
    fn reads_colors_attributes_cursor_and_concealed_cells() {
        let frame = parse("\x1b[1;4;38;2;1;2;3;48;5;196mAB\x1b[7mC\x1b[8mD");
        assert_eq!(frame.text(), "ABC");
        assert_eq!(frame.cursor, Some((4, 0)));
        let run = &frame.rows[0][0];
        assert_eq!(
            (run.foreground, run.background, run.width),
            (0x010203, 0xff0000, 2)
        );
        assert!(run.bold && run.underline);
        assert_eq!(frame.rows[0][1].foreground, 0xff0000);
        assert_eq!(frame.rows[0][1].background, 0x010203);
    }

    #[test]
    fn faint_and_italic_text_look_different_from_typed_text() {
        let frame = parse("A\x1b[2;3mB\x1b[22;23mC");
        assert_eq!(frame.text(), "ABC");
        let row = &frame.rows[0];
        assert_eq!(row.len(), 3);
        assert!(row[1].italic && !row[0].italic && !row[2].italic);
        assert_eq!(row[0].foreground, row[2].foreground);
        assert_eq!(
            row[1].foreground,
            blend(row[0].foreground, row[0].background, 0.55)
        );
        assert_ne!(row[1].foreground, row[0].foreground);
    }

    #[test]
    fn codex_requires_the_live_composer_and_never_a_draft_or_dialog() {
        let capture = |text: &str| {
            let mut term = Term::new(
                Default::default(),
                &GridSize {
                    cols: 100,
                    rows: 10,
                },
                VoidListener,
            );
            let mut parser: Processor = Processor::new();
            parser.advance(&mut term, text.as_bytes());
            Screen::capture(&term)
        };
        // Codex 0.166 draws a dim placeholder with a visible cursor at column 2.
        let prompt = "\x1b[7;1H› \x1b[2mAsk Codex to do anything\x1b[0m\x1b[9;3HContext 0% used\x1b[10;3H? for shortcuts\x1b[7;3H";
        let mut live = capture(prompt);
        assert!(live.empty_codex_prompt());
        live.display_offset = 1;
        assert!(!live.empty_codex_prompt());
        live.display_offset = 0;
        live.selection = Some("selected".to_owned());
        assert!(!live.empty_codex_prompt());
        for change in [
            "\x1b[?25l",           // dialog hid the cursor
            "\x1b[7;5H",           // cursor inside a draft
            "\x1b[7;3Hn\x1b[7;3H", // edited first character, then Home
            "\x1b[8;3Hsecond line\x1b[7;3H",
            "\x1b[7;3H\x1b[K", // incomplete redraw
            "\x1b[6;1HContinue?\x1b[7;3H",
            "\x1b[7;1H› 1. Yes\x1b[7;3H",
        ] {
            assert!(
                !capture(&format!("{prompt}{change}")).empty_codex_prompt(),
                "{change:?}"
            );
        }
        assert!(!capture("› \x1b[2mAsk Codex\x1b[0m\x1b[1;3H").empty_codex_prompt());
        assert!(
            capture("─────\r\n› \x1b[2mAsk Codex\x1b[0m\r\n─────\x1b[2;3H").empty_codex_prompt()
        );
    }

    #[test]
    fn only_an_input_box_without_a_draft_is_an_empty_prompt() {
        let parse = |data: &str| {
            let mut term = Term::new(
                Default::default(),
                &GridSize { cols: 16, rows: 8 },
                VoidListener,
            );
            let mut parser: Processor = Processor::new();
            parser.advance(&mut term, data.as_bytes());
            Screen::capture(&term)
        };
        let boxed = |inner: &str| {
            parse(&format!(
                "› old message\r\n────────\r\n{inner}\r\n────────\r\n  status"
            ))
            .empty_prompt()
        };
        // Allow placeholders, empty prompts and suggestions under the cursor.
        assert!(boxed("› \x1b[2mAsk Codex\x1b[0m"));
        assert!(boxed("❯\u{a0}"));
        assert!(boxed("❯ \x1b[7mR\x1b[0;2mun tests\x1b[0m"));
        // Reject drafts, including multiline input.
        assert!(!boxed("› dont worry"));
        assert!(!boxed("❯ y"));
        assert!(!boxed("› \r\n  second line"));
        // Skip dialogs, shells and clipped prompts.
        assert!(!parse("Run this?\r\n❯ 1. Yes\r\n  2. No").empty_prompt());
        assert!(!parse("PS C:\\>").empty_prompt());
        assert!(!parse("────────\r\n› ").empty_prompt());
    }

    #[test]
    fn reads_a_proposed_prompt_but_not_drafts_or_examples() {
        let suggestion = |inner: &str| {
            let mut term = Term::new(
                Default::default(),
                &GridSize { cols: 24, rows: 8 },
                VoidListener,
            );
            let mut parser: Processor = Processor::new();
            let data = format!("done\r\n────────\r\n{inner}\r\n────────\r\n  status");
            parser.advance(&mut term, data.as_bytes());
            Screen::capture(&term).suggestion()
        };
        let text = |s: &str| Some(s.to_owned());
        assert_eq!(
            suggestion("❯\u{a0}\x1b[2mrun the tests\x1b[0m"),
            text("run the tests")
        );
        assert_eq!(
            suggestion("❯ \x1b[7mu\x1b[0;2mpdate the project\r\n  page listings\x1b[0m"),
            text("update the project page listings")
        );
        assert_eq!(suggestion("❯ "), None);
        assert_eq!(suggestion("❯ my draft"), None);
        assert_eq!(suggestion("❯ \x1b[2mTry \"fix lint\"\x1b[0m"), None);
        assert_eq!(suggestion("› \x1b[2mAsk Codex to do it\x1b[0m"), None);
    }

    #[test]
    fn reports_when_the_program_wants_mouse_clicks() {
        assert!(!parse("plain").mouse);
        assert!(parse("\x1b[?1000h\x1b[?1006h").mouse);
        assert!(!parse("\x1b[?1000h\x1b[?1000l").mouse);
    }

    #[test]
    fn wide_and_combining_text_keeps_columns_and_line_breaks() {
        let frame = parse("  \u{754c}e\u{301}X\r\n\r\nz\x1b[?25l");
        assert_eq!(frame.cursor, None);
        assert_eq!(frame.text(), "  \u{754c}e\u{301}X\n\nz");
        assert_eq!(frame.rows[0][1].width, 2);
        assert_eq!(frame.rows[0][3].column, 5);
    }
}
