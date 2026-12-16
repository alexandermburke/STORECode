//! Syntax colors for diffs. Whole files are parsed on a worker, then split by
//! line. A row uses its colors only when the line text still matches.
use gpui_kit::component::{
    highlighter::{HighlightTheme, SyntaxHighlighter},
    Rope,
};
use gpui_kit::HighlightStyle;
use std::ops::Range;
use store_code_core::tree::language;
use store_code_git::diff::DiffLine;

pub type Spans = Vec<(Range<usize>, HighlightStyle)>;

const MAX_BYTES: usize = 512 * 1024;
/// Files kept before stale entries are dropped.
pub const CACHED_FILES: usize = 64;

pub struct Line {
    text: String,
    pub spans: Spans,
}

pub struct FileSyntax {
    /// Review generation and comparison mode the colors were built for.
    pub version: (u64, bool),
    pub before: Vec<Line>,
    pub after: Vec<Line>,
}

impl FileSyntax {
    pub fn spans(&self, line: &DiffLine) -> Spans {
        let (lines, index, text) = match line {
            DiffLine::Removed { old, text } => (&self.before, *old, text),
            DiffLine::Added { new, text } | DiffLine::Context { new, text, .. } => {
                (&self.after, *new, text)
            }
            DiffLine::Header(_) => return Vec::new(),
        };
        lines
            .get(index as usize)
            .filter(|line| line.text == *text)
            .map(|line| line.spans.clone())
            .unwrap_or_default()
    }
}

pub fn highlight(path: &str, text: &str, theme: &HighlightTheme) -> Vec<Line> {
    let Some(language) = language(path).filter(|_| text.len() <= MAX_BYTES) else {
        return Vec::new();
    };
    let mut parser = SyntaxHighlighter::new(language);
    parser.update(None, &Rope::from_str(text), None);
    split(text, &parser.styles(&(0..text.len()), theme))
}

fn split(text: &str, styles: &[(Range<usize>, HighlightStyle)]) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut start = 0;
    let mut next = 0;
    for raw in text.split_inclusive('\n') {
        let content = raw.strip_suffix('\n').unwrap_or(raw);
        let content = content.strip_suffix('\r').unwrap_or(content);
        let end = start + content.len();
        while styles
            .get(next)
            .is_some_and(|(range, _)| range.end <= start)
        {
            next += 1;
        }
        let spans = styles[next..]
            .iter()
            .take_while(|(range, _)| range.start < end)
            .filter(|(_, style)| *style != HighlightStyle::default())
            .map(|(range, style)| {
                let from = range.start.max(start) - start;
                let to = range.end.min(end).saturating_sub(start);
                (from..to, *style)
            })
            .filter(|(range, _)| {
                range.start < range.end
                    && content.is_char_boundary(range.start)
                    && content.is_char_boundary(range.end)
            })
            .collect();
        lines.push(Line {
            text: content.to_owned(),
            spans,
        });
        start += raw.len();
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multiline_tokens_color_each_line_and_stale_lines_stay_plain() {
        let text = "/* café\r\n   two */\r\nclass A {}\r\n";
        let lines = highlight("A.java", text, &HighlightTheme::default_dark());
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0].text, "/* café");
        assert!(lines.iter().all(|line| !line.spans.is_empty()));
        for line in &lines {
            for (range, _) in &line.spans {
                assert!(line.text.get(range.clone()).is_some());
            }
        }
        let file = FileSyntax {
            version: (0, true),
            before: Vec::new(),
            after: lines,
        };
        let added = |text: &str| DiffLine::Added {
            new: 2,
            text: text.into(),
        };
        assert!(!file.spans(&added("class A {}")).is_empty());
        assert!(file.spans(&added("class B {}")).is_empty());
    }

    #[test]
    fn every_mapped_language_has_a_grammar() {
        for (path, text) in [
            ("a.rs", "fn main() {}"),
            ("a.js", "const a = 'b';"),
            ("a.ts", "const a: string = 'b';"),
            ("a.tsx", "const a = <b>c</b>;"),
            ("a.py", "def a(): return 'b'"),
            ("a.json", "{\"a\": 1}"),
            ("a.md", "# Title\n"),
            ("a.toml", "a = 'b'"),
            ("a.yaml", "a: 'b'"),
            ("a.css", "a { color: red; }"),
            ("a.html", "<a href=\"b\">c</a>"),
            ("a.sh", "echo 'a'"),
            ("a.sql", "SELECT 1 FROM a;"),
            ("a.java", "class A {}"),
            ("a.kt", "fun a() = 'b'"),
            ("a.go", "package a"),
            ("a.c", "int a = 1;"),
            ("a.cpp", "class A {};"),
            ("a.cs", "class A {}"),
        ] {
            let lines = highlight(path, text, &HighlightTheme::default_dark());
            assert!(lines.iter().any(|line| !line.spans.is_empty()), "{path}");
        }
        assert!(highlight("a.txt", "class", &HighlightTheme::default_dark()).is_empty());
    }
}
