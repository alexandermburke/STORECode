//! A faint text-art lotus behind Orchestrate, in the spirit of the Codex CLI
//! welcome animation. Frames come from the app icon's petal paths, so the two
//! always show the same flower. While agents work it turns into a picture of
//! what they report, drawn from the bottom up as their plan steps finish.
use crate::sketch::{sample, Stage};
use crate::splash::PETALS;
use crate::theme;
use gpui_kit::*;
use std::f32::consts::TAU;
use std::sync::OnceLock;
use store_code_agents::scene::Scene;

const COLUMNS: usize = 100;
const ROWS: usize = 44;
/// Frames in one open and close cycle, about eight seconds at the poll rate.
const CYCLE: usize = 88;
const FONT: f32 = 11.;
const LINE: f32 = 13.;
const OPACITY: f32 = 0.34;
/// Fainter behind a list of agents, so text stays easy to read.
const BEHIND_TEXT: f32 = 0.13;
/// In the empty space beside the text.
const BESIDE_TEXT: f32 = 0.4;
/// Widest text column in Orchestrate, and the room the art needs next to it.
pub const TEXT_WIDTH: f32 = 1080.;
pub const ART_WIDTH: f32 = 700.;
/// Light to dense, so the moving light reads as depth.
const SHADES: [char; 8] = ['.', ':', '-', '=', '+', '*', '%', '#'];
/// How many of the lightest shades unfinished petals use.
const SKETCH: usize = 2;
/// Shades for the finished part of a picture, with more steps for rounding.
const SOLID: [char; 10] = ['.', ':', '-', '=', '+', '*', 'o', '%', '#', '@'];
/// The picture layer for backgrounds such as a page.
const PAPER: usize = 3;
/// Picture colors by layer. The flower's own purples are too dark for outlines.
const PICTURE: [u32; 4] = [0xffb070, 0xf77983, 0xe56aa5, 0xc07ad0];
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
    0.5 - 0.5 * (phase * TAU).cos()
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

/// A steady value from 0 to 1 for each character, so a change of picture
/// scatters instead of sweeping.
fn scatter(row: usize, column: usize) -> f32 {
    let mixed = (row * 7919 + column * 104_729) ^ (row * column * 31);
    (mixed.wrapping_mul(2_654_435_761) >> 7) as f32 % 997. / 997.
}

/// How one color layer covers a character, sampled on a small grid.
struct Cover {
    /// Share of the character, from 0 to 1.
    share: f32,
    /// Which way the mass lies, in icon units.
    pull: Point2,
}

const ACROSS: usize = 3;
const DOWN: usize = 4;

/// The line that follows an edge, for the unfinished part of a picture.
fn line_glyph(cover: &Cover) -> char {
    let (x, y) = cover.pull;
    if x.abs() > 2.4 * y.abs() {
        '|'
    } else if y.abs() > 2.4 * x.abs() {
        match (y > 0., cover.share) {
            (true, share) if share < 0.45 => '_',
            (false, share) if share < 0.35 => '\'',
            _ => '-',
        }
    } else if x * y > 0. {
        '/'
    } else {
        '\\'
    }
}

/// A character whose own shape matches a filled edge, as in `d8b` and `Y8P`.
fn solid_glyph(cover: &Cover) -> char {
    let (x, y) = cover.pull;
    let small = cover.share < 0.4;
    if x.abs() > 2.4 * y.abs() {
        if small {
            '|'
        } else if x > 0. {
            '['
        } else {
            ']'
        }
    } else if y.abs() > 2.4 * x.abs() {
        match (y > 0., small) {
            (true, true) => '_',
            (true, false) => 'o',
            (false, true) => '\'',
            (false, false) => '"',
        }
    } else {
        match (x > 0., y > 0., small) {
            (true, true, true) => '.',
            (false, true, true) => '.',
            (true, false, true) => '`',
            (false, false, true) => '\'',
            (true, true, false) => 'd',
            (false, true, false) => 'b',
            (true, false, false) => 'Y',
            (false, false, false) => 'P',
        }
    }
}

/// One character of a picture. `built` is the finished part.
fn picture_cell(scene: Scene, (x, y): Point2, time: f32, built: bool) -> Cell {
    let (wide, tall) = (128. / COLUMNS as f32, 128. / ROWS as f32);
    // Reach slightly past the character, so an edge between two still shows.
    let spot = |i: usize, j: usize| {
        let dx = ((i as f32 + 0.5) / ACROSS as f32 - 0.5) * wide * 1.25;
        let dy = ((j as f32 + 0.5) / DOWN as f32 - 0.5) * tall * 1.15;
        (dx, dy)
    };
    let mut inks = [[None; ACROSS]; DOWN];
    let mut counts = [0usize; PAPER + 1];
    let mut light = [0f32; PAPER + 1];
    for (j, row) in inks.iter_mut().enumerate() {
        for (i, ink) in row.iter_mut().enumerate() {
            let (dx, dy) = spot(i, j);
            *ink = sample(scene, (x + dx, y + dy), time).map(|(layer, bright)| {
                counts[layer] += 1;
                light[layer] += bright;
                layer
            });
        }
    }
    let total = ACROSS * DOWN;
    let cover = |wanted: &dyn Fn(usize) -> bool| {
        let (mut count, mut pull) = (0, (0., 0.));
        for (j, row) in inks.iter().enumerate() {
            for (i, ink) in row.iter().enumerate() {
                if ink.is_some_and(wanted) {
                    let (dx, dy) = spot(i, j);
                    count += 1;
                    pull = (pull.0 + dx, pull.1 + dy);
                }
            }
        }
        Cover {
            share: count as f32 / total as f32,
            pull,
        }
    };
    let filled: usize = counts.iter().sum();
    let main = (0..=PAPER).max_by_key(|&layer| (counts[layer], PAPER - layer))?;
    if filled == 0 {
        return None;
    }
    let tone = |layer: usize| layer + PETALS.len();
    // Soft bands of light sweep across, so every part keeps moving.
    let sweep = ((x + y * 0.6) / 110. - time * 2.).rem_euclid(1.);
    let sheen = (1. - (sweep - 0.5).abs() * 7.).max(0.);
    if !built {
        // Unfinished work is a light line drawing with the same shapes inside.
        if filled * 10 < total * 9 {
            let part = cover(&|_| true);
            return (part.share > 0.15).then(|| (line_glyph(&part), tone(main)));
        }
        let bright = light[main] / counts[main] as f32 + sheen * 0.25;
        let shade = match bright {
            b if b < 0.3 => return None,
            b if b < 0.6 => '.',
            b if b < 0.85 => ':',
            _ => '-',
        };
        return Some((shade, tone(main)));
    }
    if filled * 10 < total * 9 {
        let part = cover(&|_| true);
        return (part.share > 0.12).then(|| (solid_glyph(&part), tone(main)));
    }
    let bright = light[main] / counts[main] as f32;
    let shade = (bright + sheen * 0.22).clamp(0., 1.) * (SOLID.len() - 1) as f32;
    Some((SOLID[shade.round() as usize], tone(main)))
}

fn frame(tick: usize, stage: &Stage) -> Vec<Vec<Cell>> {
    let outlines = outlines();
    let opens: [f32; PETALS.len()] = std::array::from_fn(|layer| bloom(tick, layer));
    let time = (tick % CYCLE) as f32 / CYCLE as f32;
    let morph = stage.morph();
    // Pictures use most of the square, so progress maps onto that part.
    let drawn = 120. - 112. * stage.fill;
    (0..ROWS)
        .map(|row| {
            (0..COLUMNS)
                .map(|column| {
                    let x = (column as f32 + 0.5) * 128. / COLUMNS as f32;
                    let y = (row as f32 + 0.5) * 128. / ROWS as f32;
                    let scene = if scatter(row, column) < morph {
                        stage.shot.scene
                    } else {
                        stage.from
                    };
                    let built = stage.fill > 0.99 || y >= drawn;
                    if scene != Scene::Lotus {
                        return picture_cell(scene, (x, y), time, built);
                    }
                    // Mirrored petals share one outline on the left side.
                    let left = (if x > 64. { 128. - x } else { x }, y);
                    let layer = (0..PETALS.len()).rev().find(|&layer| {
                        let at = if PETALS[layer].2 { left } else { (x, y) };
                        contains(&outlines[layer], unsway(at, layer, opens[layer]))
                    })?;
                    // Rings of light move out from the base of the flower.
                    let distance = ((x - ROOT.0).powi(2) + (y - ROOT.1).powi(2)).sqrt();
                    let wave = 0.5 + 0.5 * (distance * 0.11 - time * TAU * 2. + layer as f32).sin();
                    let range = if built { SHADES.len() } else { SKETCH };
                    let shade = (wave * range as f32) as usize;
                    Some((SHADES[shade.min(range - 1)], layer))
                })
                .collect()
        })
        .collect()
}

fn color(layer: usize) -> Hsla {
    if let Some(picture) = layer.checked_sub(PETALS.len()) {
        return rgb(PICTURE[picture.min(PICTURE.len() - 1)]).into();
    }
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

/// Where the art sits in Orchestrate.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// No agents, so nothing to read.
    Alone,
    Behind,
    Beside,
}

/// The art at one tick, centered in its space. It never takes clicks.
pub fn backdrop(tick: usize, stage: &Stage, place: Place) -> impl IntoElement {
    let caption = (place == Place::Beside && !stage.shot.agent.is_empty()).then(|| {
        let agent = &stage.shot.agent;
        let doing = stage.shot.scene.label();
        match stage.shot.steps {
            Some((done, total)) => format!("{agent}  ·  {doing}  ·  {done} of {total} steps"),
            None => format!("{agent}  ·  {doing}"),
        }
    });
    let art = div()
        .overflow_hidden()
        .flex()
        .flex_col()
        .items_center()
        .opacity(match place {
            Place::Alone => OPACITY,
            Place::Behind => BEHIND_TEXT,
            Place::Beside => BESIDE_TEXT,
        })
        .font_family(theme::MONO_FONT)
        .text_size(px(FONT))
        .line_height(px(LINE))
        .children(frame(tick, stage).iter().map(|cells| {
            div()
                .flex_none()
                .h(px(LINE))
                .whitespace_nowrap()
                .child(line(cells))
        }));
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .right_0()
        .left(px(if place == Place::Beside {
            TEXT_WIDTH
        } else {
            0.
        }))
        .overflow_hidden()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_3()
        .child(art)
        .children(caption.map(|text| {
            div()
                .flex_none()
                .text_xs()
                .text_color(rgb(theme::TEXT_FAINT))
                .child(text)
        }))
}

/// A still frame with the flower open, for reduced motion.
pub const STILL: usize = CYCLE / 2;

#[cfg(test)]
mod tests {
    use super::{Cell, COLUMNS, CYCLE, PETALS, ROWS, SOLID, STILL};
    use crate::sketch::Stage;
    use store_code_agents::scene::{Scene, Shot};

    fn frame(tick: usize) -> Vec<Vec<Cell>> {
        super::frame(tick, &Stage::still(&[]))
    }

    fn picture(scene: Scene, steps: Option<(usize, usize)>, tick: usize) -> Vec<Vec<Cell>> {
        let agent = "a".into();
        let shot = Shot {
            agent,
            scene,
            steps,
        };
        super::frame(tick, &Stage::still(&[shot]))
    }

    #[test]
    fn every_scene_is_visible_distinct_and_loops() {
        let mut seen = Vec::new();
        for scene in Scene::ALL {
            let art = picture(scene, None, STILL);
            let count = art.iter().flatten().flatten().count();
            assert!((400..3600).contains(&count), "{scene:?} has {count} cells");
            assert_eq!(picture(scene, None, 5), picture(scene, None, 5 + CYCLE));
            assert!(!seen.contains(&art), "{scene:?} repeats");
            seen.push(art);
        }
    }

    /// Writes every picture as characters and colors, to check by eye.
    /// Set `ART_DUMP` to a file path and run with `--ignored`.
    #[test]
    #[ignore]
    fn dump_pictures() {
        let Ok(path) = std::env::var("ART_DUMP") else {
            return;
        };
        let mut out = String::new();
        for scene in Scene::ALL {
            for (steps, tick) in [((1, 3), 0), ((2, 3), CYCLE / 3), ((3, 3), CYCLE * 2 / 3)] {
                out += &format!("= {scene:?} {} of {}\n", steps.0, steps.1);
                for row in picture(scene, Some(steps), tick) {
                    for cell in row {
                        let (c, tone) = cell.unwrap_or((' ', 0));
                        out.push(c);
                        out.push((b'0' + tone as u8) as char);
                    }
                    out.push('\n');
                }
            }
        }
        for scene in [Scene::Read, Scene::Build, Scene::Debug] {
            for step in 0..12 {
                out += &format!("= Motion{scene:?} {step}\n");
                for row in picture(scene, None, CYCLE * step / 12) {
                    for cell in row {
                        let (c, tone) = cell.unwrap_or((' ', 0));
                        out.push(c);
                        out.push((b'0' + tone as u8) as char);
                    }
                    out.push('\n');
                }
            }
        }
        std::fs::write(path, out).unwrap();
        for scene in Scene::ALL {
            let start = std::time::Instant::now();
            for tick in 0..CYCLE {
                std::hint::black_box(picture(scene, Some((1, 2)), tick));
            }
            println!("{scene:?} {:?} a frame", start.elapsed() / CYCLE as u32);
        }
    }

    #[test]
    fn every_scene_keeps_moving_at_any_progress() {
        for scene in Scene::ALL {
            for steps in [None, Some((0, 4)), Some((2, 4)), Some((4, 4))] {
                for tick in 0..CYCLE {
                    let still = picture(scene, steps, tick) == picture(scene, steps, tick + 3);
                    assert!(!still, "{scene:?} stops at {tick} with {steps:?}");
                }
            }
        }
    }

    #[test]
    fn finished_steps_fill_the_picture_from_the_bottom() {
        let dense = |done| {
            let art = picture(Scene::Build, Some((done, 4)), STILL);
            let row = |r: &Vec<Cell>| {
                r.iter()
                    .flatten()
                    .filter(|c| SOLID[2..].contains(&c.0) && !"-".contains(c.0))
                    .count()
            };
            let counts: Vec<_> = art.iter().map(row).collect();
            let top: usize = counts[..ROWS / 2].iter().sum();
            (top, counts.iter().sum::<usize>())
        };
        assert_eq!(dense(0).1, 0);
        assert_eq!(dense(1).0, 0);
        assert!(dense(1).1 > 0 && dense(2).1 > dense(1).1 && dense(4).1 > dense(2).1);
    }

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
