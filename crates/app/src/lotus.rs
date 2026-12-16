//! A faint text-art lotus behind Orchestrate, in the spirit of the Codex CLI
//! welcome animation. Frames come from the app icon's petal paths, so the two
//! always show the same flower.
use crate::splash::PETALS;
use crate::theme;
use gpui_kit::*;
use std::sync::OnceLock;

const COLUMNS: usize = 84;
const ROWS: usize = 38;
/// Frames in one open and close cycle, about eight seconds at the poll rate.
const CYCLE: usize = 88;
const FONT: f32 = 13.;
const LINE: f32 = 15.;
const OPACITY: f32 = 0.34;
/// Fainter behind a list of agents, so text stays easy to read.
const BEHIND_TEXT: f32 = 0.13;
/// Light to dense, so the moving light reads as depth.
const SHADES: [char; 8] = ['.', ':', '-', '=', '+', '*', '%', '#'];
/// The bottom of the flower, where every petal is attached.
const ROOT: (f32, f32) = (64., 108.);

type Point2 = (f32, f32);

/// One character and the petal layer it belongs to.
type Cell = Option<(char, usize)>;

/// Flatten an icon path. The icon uses absolute M, C, Q and Z commands.
fn outline(path: &str) -> Vec<Point2> {
    let mut spaced = String::new();
    for c in path.chars() {
        if c.is_ascii_alphabetic() {
            spaced.extend([' ', c, ' ']);
        } else {
            spaced.push(if c == ',' { ' ' } else { c });
        }
    }
    let mut points: Vec<Point2> = Vec::new();
    let mut command = 'M';
    let mut numbers: Vec<f32> = Vec::new();
    for token in spaced.split_whitespace() {
        let Ok(number) = token.parse::<f32>() else {
            command = token.chars().next().unwrap_or('Z');
            numbers.clear();
            continue;
        };
        numbers.push(number);
        let needed = match command {
            'C' => 6,
            'Q' => 4,
            _ => 2,
        };
        if numbers.len() < needed {
            continue;
        }
        let end = (numbers[needed - 2], numbers[needed - 1]);
        let start = points.last().copied().unwrap_or(end);
        if needed == 2 {
            points.push(end);
        } else {
            for step in 1..=10 {
                let t = step as f32 / 10.;
                let u = 1. - t;
                let at = |axis: usize, from: f32, to: f32| {
                    if needed == 6 {
                        u.powi(3) * from
                            + 3. * u * u * t * numbers[axis]
                            + 3. * u * t * t * numbers[axis + 2]
                            + t.powi(3) * to
                    } else {
                        u * u * from + 2. * u * t * numbers[axis] + t * t * to
                    }
                };
                points.push((at(0, start.0, end.0), at(1, start.1, end.1)));
            }
        }
        numbers.clear();
    }
    points
}

fn outlines() -> &'static [Vec<Point2>; PETALS.len()] {
    static OUTLINES: OnceLock<[Vec<Point2>; PETALS.len()]> = OnceLock::new();
    OUTLINES.get_or_init(|| PETALS.map(|(_, path, _)| outline(path)))
}

fn contains(shape: &[Point2], (x, y): Point2) -> bool {
    let mut inside = false;
    let mut previous = shape[shape.len() - 1];
    for &point in shape {
        if (point.1 > y) != (previous.1 > y) {
            let cross = (previous.0 - point.0) * (y - point.1) / (previous.1 - point.1) + point.0;
            inside ^= x < cross;
        }
        previous = point;
    }
    inside
}

/// How open a petal layer is. Outer petals follow the center.
fn bloom(tick: usize, layer: usize) -> f32 {
    let phase = (tick % CYCLE) as f32 / CYCLE as f32 - layer as f32 * 0.05;
    0.5 - 0.5 * (phase * std::f32::consts::TAU).cos()
}

/// Undo the petal's sway to find where a screen point falls in the icon.
fn unsway((x, y): Point2, layer: usize, open: f32) -> Point2 {
    let scale = 0.9 + 0.1 * open;
    // Side petals fold up toward the center as the flower closes.
    let angle = (1. - open) * 0.09 * layer as f32;
    let (sin, cos) = angle.sin_cos();
    let (dx, dy) = ((x - ROOT.0) / scale, (y - ROOT.1) / scale);
    (ROOT.0 + dx * cos + dy * sin, ROOT.1 - dx * sin + dy * cos)
}

fn frame(tick: usize) -> Vec<Vec<Cell>> {
    let outlines = outlines();
    let opens: [f32; PETALS.len()] = std::array::from_fn(|layer| bloom(tick, layer));
    let light = (tick % CYCLE) as f32 / CYCLE as f32 * std::f32::consts::TAU;
    (0..ROWS)
        .map(|row| {
            (0..COLUMNS)
                .map(|column| {
                    let x = (column as f32 + 0.5) * 128. / COLUMNS as f32;
                    let y = (row as f32 + 0.5) * 128. / ROWS as f32;
                    // Mirrored petals share one outline on the left side.
                    let left = (if x > 64. { 128. - x } else { x }, y);
                    let layer = (0..PETALS.len()).rev().find(|&layer| {
                        let at = if PETALS[layer].2 { left } else { (x, y) };
                        contains(&outlines[layer], unsway(at, layer, opens[layer]))
                    })?;
                    // Rings of light move out from the base of the flower.
                    let distance = ((x - ROOT.0).powi(2) + (y - ROOT.1).powi(2)).sqrt();
                    let wave = 0.5 + 0.5 * (distance * 0.11 - light * 2. + layer as f32).sin();
                    let shade = (wave * SHADES.len() as f32) as usize;
                    Some((SHADES[shade.min(SHADES.len() - 1)], layer))
                })
                .collect()
        })
        .collect()
}

fn color(layer: usize) -> Hsla {
    let hex = PETALS[layer].0.trim_start_matches('#');
    rgb(u32::from_str_radix(hex, 16).unwrap_or(theme::TEXT_FAINT)).into()
}

/// Text and color runs for one row, with one run per stretch of a petal.
fn line(cells: &[Cell]) -> StyledText {
    let mut text = String::with_capacity(COLUMNS);
    let mut runs: Vec<(std::ops::Range<usize>, usize)> = Vec::new();
    for cell in cells {
        let start = text.len();
        text.push(cell.map_or(' ', |(c, _)| c));
        let Some((_, layer)) = *cell else { continue };
        match runs.last_mut() {
            Some((range, last)) if *last == layer && range.end == start => range.end = text.len(),
            _ => runs.push((start..text.len(), layer)),
        }
    }
    StyledText::new(text).with_highlights(runs.into_iter().map(|(range, layer)| {
        let style = HighlightStyle {
            color: Some(color(layer)),
            ..Default::default()
        };
        (range, style)
    }))
}

/// The flower at one tick, centered in its parent. It never takes clicks.
pub fn backdrop(tick: usize, behind_text: bool) -> impl IntoElement {
    div()
        .absolute()
        .inset_0()
        .overflow_hidden()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .opacity(if behind_text { BEHIND_TEXT } else { OPACITY })
        .font_family(theme::MONO_FONT)
        .text_size(px(FONT))
        .line_height(px(LINE))
        .children(frame(tick).iter().map(|cells| {
            div()
                .flex_none()
                .h(px(LINE))
                .whitespace_nowrap()
                .child(line(cells))
        }))
}

/// A still frame with the flower open, for reduced motion.
pub const STILL: usize = CYCLE / 2;

#[cfg(test)]
mod tests {
    use super::{frame, Cell, COLUMNS, CYCLE, PETALS, ROWS, STILL};

    fn layers(tick: usize) -> Vec<Vec<Option<usize>>> {
        let petal = |cell: Cell| cell.map(|(_, layer)| layer);
        let row = |cells: Vec<Cell>| cells.into_iter().map(petal).collect();
        frame(tick).into_iter().map(row).collect()
    }

    #[test]
    fn every_petal_shows_and_the_flower_is_symmetric() {
        let open = layers(STILL);
        for layer in 0..PETALS.len() {
            let count = open.iter().flatten().filter(|c| **c == Some(layer)).count();
            assert!(count > 20, "layer {layer} has {count} cells");
        }
        for row in &open {
            let side: Vec<_> = row.iter().filter(|c| c.is_some_and(|l| l > 0)).collect();
            assert_eq!(side.len() % 2, 0);
        }
    }

    #[test]
    fn the_flower_moves_loops_and_keeps_its_size() {
        assert_ne!(frame(0), frame(CYCLE / 4));
        assert_ne!(layers(0), layers(STILL));
        assert_eq!(frame(3), frame(3 + CYCLE));
        for tick in 0..CYCLE {
            let frame = frame(tick);
            assert_eq!(frame.len(), ROWS);
            assert!(frame.iter().all(|row| row.len() == COLUMNS));
        }
    }
}
